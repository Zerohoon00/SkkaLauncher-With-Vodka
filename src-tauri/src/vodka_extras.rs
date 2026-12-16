// src-tauri/src/vodka_extras.rs
// CPU 호환성 사전 체크 (x86-64-v3/AVX2), 외부 세이브 자동 탐색/가져오기, VISE 개별 토글
use anyhow::{anyhow, bail, Context, Result};
use serde::Serialize;
use std::collections::HashSet;
use std::fs::{self, File};
use std::io::Read;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

#[derive(Debug, Clone, Serialize)]
pub struct CpuCompatResult {
    pub compatible: bool,
    pub requires_v3: bool,
    pub missing: Vec<String>,
    pub message: String,
}

fn scan_exe_for_v3_marker(vodka_exe: &Path) -> Option<bool> {
    const MARKER: &[u8] = b"VODKA-CPU:x86-64-v3;";
    const CHUNK_SIZE: usize = 64 * 1024;

    let mut file = File::open(vodka_exe).ok()?;
    let mut buf = vec![0u8; CHUNK_SIZE + MARKER.len()];
    let mut carry = 0usize;

    loop {
        let n = file.read(&mut buf[carry..]).ok()?;
        if n == 0 {
            break;
        }
        let total = carry + n;
        if buf[..total].windows(MARKER.len()).any(|w| w == MARKER) {
            return Some(true);
        }
        if total >= MARKER.len() {
            let keep = MARKER.len() - 1;
            buf.copy_within(total - keep..total, 0);
            carry = keep;
        } else {
            carry = total;
        }
    }
    Some(false)
}

pub fn check_cpu_compat(vodka_exe: &Path) -> CpuCompatResult {
    #[allow(unused_mut)]
    let mut missing: Vec<String> = Vec::new();

    #[cfg(target_arch = "x86_64")]
    {
        let checks: [(&str, bool); 15] = [
            ("avx2", std::is_x86_feature_detected!("avx2")),
            ("avx", std::is_x86_feature_detected!("avx")),
            ("bmi1", std::is_x86_feature_detected!("bmi1")),
            ("bmi2", std::is_x86_feature_detected!("bmi2")),
            ("f16c", std::is_x86_feature_detected!("f16c")),
            ("fma", std::is_x86_feature_detected!("fma")),
            ("lzcnt", std::is_x86_feature_detected!("lzcnt")),
            ("movbe", std::is_x86_feature_detected!("movbe")),
            ("xsave", std::is_x86_feature_detected!("xsave")),
            ("sse3", std::is_x86_feature_detected!("sse3")),
            ("ssse3", std::is_x86_feature_detected!("ssse3")),
            ("sse4.1", std::is_x86_feature_detected!("sse4.1")),
            ("sse4.2", std::is_x86_feature_detected!("sse4.2")),
            ("popcnt", std::is_x86_feature_detected!("popcnt")),
            ("cmpxchg16b", std::is_x86_feature_detected!("cmpxchg16b")),
        ];
        for (name, supported) in checks {
            if !supported {
                missing.push(name.to_string());
            }
        }
    }

    let requires_v3 = scan_exe_for_v3_marker(vodka_exe).unwrap_or(false);

    if missing.is_empty() {
        return CpuCompatResult {
            compatible: true,
            requires_v3,
            missing,
            message: "CPU가 x86-64-v3(AVX2 포함) 명령어 세트를 모두 지원해요.".to_string(),
        };
    }

    let missing_list = missing.join(", ").to_ascii_uppercase();
    if requires_v3 {
        CpuCompatResult {
            compatible: false,
            requires_v3: true,
            missing,
            message: format!(
                "현재 VODKA 빌드는 x86-64-v3 CPU를 요구하지만 다음 명령어가 지원되지 않습니다: {missing_list}"
            ),
        }
    } else if missing.iter().any(|f| f == "avx2") {
        CpuCompatResult {
            compatible: true,
            requires_v3: false,
            missing,
            message: format!(
                "주의: CPU에서 AVX2 등 확장 명령어({missing_list})가 감지되지 않았습니다."
            ),
        }
    } else {
        CpuCompatResult {
            compatible: true,
            requires_v3: false,
            missing,
            message: format!(
                "일부 x86-64-v3 확장 명령어({missing_list})가 없지만 현재 빌드와 호환됩니다."
            ),
        }
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct ExternalSaveSource {
    pub data_dir: String,
    pub label: String,
    pub slots: usize,
    pub newest_epoch: u64,
}

fn canonical_lower(path: &Path) -> String {
    fs::canonicalize(path)
        .unwrap_or_else(|_| path.to_path_buf())
        .to_string_lossy()
        .to_lowercase()
}

fn system_time_to_epoch(t: SystemTime) -> u64 {
    t.duration_since(UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0)
}

fn walk_save_slots(dir: &Path, depth: usize, slots: &mut usize, newest_epoch: &mut u64) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        let file_name = entry.file_name().to_string_lossy().to_string();
        if file_name.starts_with("saves.backup.") {
            continue;
        }
        let Ok(meta) = entry.metadata() else {
            continue;
        };
        if let Ok(m) = meta.modified() {
            *newest_epoch = (*newest_epoch).max(system_time_to_epoch(m));
        }
        if meta.is_dir() {
            if file_name.to_ascii_uppercase().starts_with("SARC") {
                *slots += 1;
                if let Ok(sub_entries) = fs::read_dir(&path) {
                    for sub in sub_entries.flatten() {
                        if let Ok(sm) = sub.metadata().and_then(|m| m.modified()) {
                            *newest_epoch = (*newest_epoch).max(system_time_to_epoch(sm));
                        }
                    }
                }
            } else if depth > 0 {
                walk_save_slots(&path, depth - 1, slots, newest_epoch);
            }
        } else if meta.is_file() && meta.len() > 0 && depth == 3 {
            *slots += 1;
        }
    }
}

fn inspect_save_data_dir(data_dir: &Path) -> Option<(usize, u64)> {
    let saves_dir = data_dir.join("7952987A").join("saves");
    if !saves_dir.is_dir() {
        return None;
    }

    let mut slots = 0usize;
    let mut newest_epoch = 0u64;
    if let Ok(m) = fs::metadata(&saves_dir).and_then(|m| m.modified()) {
        newest_epoch = system_time_to_epoch(m);
    }
    walk_save_slots(&saves_dir, 3, &mut slots, &mut newest_epoch);
    Some((slots, newest_epoch))
}

fn collect_candidates_under(root: &Path, depth: usize, out: &mut Vec<(PathBuf, String)>) {
    if !root.is_dir() {
        return;
    }
    if root.join("7952987A").join("saves").is_dir() {
        let label = root
            .parent()
            .and_then(|p| p.file_name())
            .map(|n| n.to_string_lossy().to_string())
            .unwrap_or_else(|| root.to_string_lossy().to_string());
        out.push((root.to_path_buf(), label));
    }
    if depth == 0 {
        return;
    }
    if let Ok(entries) = fs::read_dir(root) {
        for entry in entries.flatten() {
            let p = entry.path();
            if p.is_dir() {
                let name_lower = entry.file_name().to_string_lossy().to_lowercase();
                if name_lower == "data" || p.join("7952987A").join("saves").is_dir() || depth > 1 {
                    collect_candidates_under(&p, depth - 1, out);
                }
            }
        }
    }
}

pub fn find_external_saves(
    current_data_dir: &Path,
    extra_dir: Option<&Path>,
) -> Vec<ExternalSaveSource> {
    let current_norm = canonical_lower(current_data_dir);
    let mut raw_candidates: Vec<(PathBuf, String)> = Vec::new();

    if let Ok(local_app_data) = std::env::var("LOCALAPPDATA") {
        let local_root = PathBuf::from(&local_app_data);
        let larp_data = local_root.join("larp").join("data");
        if larp_data.is_dir() {
            raw_candidates.push((larp_data, "LarpCity (AppData)".to_string()));
        }

        if let Ok(entries) = fs::read_dir(&local_root) {
            for entry in entries.flatten() {
                let path = entry.path();
                if !path.is_dir() {
                    continue;
                }
                let name = entry.file_name().to_string_lossy().to_string();
                let lower = name.to_lowercase();
                if lower.contains("larp") || lower.contains("americas") || lower.contains("gta") {
                    collect_candidates_under(&path, 2, &mut raw_candidates);
                }
            }
        }
    }

    if let Ok(app_data) = std::env::var("APPDATA") {
        let skuza_data = PathBuf::from(app_data).join("app.skuza.vodka").join("data");
        if skuza_data.is_dir() {
            raw_candidates.push((skuza_data, "VODKA (AppData)".to_string()));
        }
    }

    if let Some(extra) = extra_dir {
        if extra.is_dir() {
            raw_candidates.push((extra.to_path_buf(), "사용자 지정 폴더".to_string()));
            let extra_data = extra.join("data");
            if extra_data.is_dir() {
                raw_candidates.push((extra_data, "사용자 지정 폴더 (data)".to_string()));
            }
        }
    }

    let mut seen: HashSet<String> = HashSet::new();
    seen.insert(current_norm);

    let mut results: Vec<ExternalSaveSource> = Vec::new();
    for (cand_path, label) in raw_candidates {
        let resolved = fs::canonicalize(&cand_path).unwrap_or_else(|_| cand_path.clone());
        let key = resolved.to_string_lossy().to_lowercase();
        if !seen.insert(key) {
            continue;
        }
        if let Some((slots, newest_epoch)) = inspect_save_data_dir(&resolved) {
            if slots > 0 {
                results.push(ExternalSaveSource {
                    data_dir: resolved.to_string_lossy().to_string(),
                    label,
                    slots,
                    newest_epoch,
                });
            }
        }
    }

    results.sort_by(|a, b| b.newest_epoch.cmp(&a.newest_epoch));
    results
}

fn copy_dir_recursive(src: &Path, dst: &Path) -> Result<(usize, usize)> {
    fs::create_dir_all(dst)
        .with_context(|| format!("대상 폴더 생성 실패: {}", dst.display()))?;
    let mut dirs = 0usize;
    let mut files = 0usize;

    for entry in fs::read_dir(src)
        .with_context(|| format!("원본 폴더 읽기 실패: {}", src.display()))?
    {
        let entry = entry?;
        let src_path = entry.path();
        let dst_path = dst.join(entry.file_name());
        let meta = entry.metadata()?;

        if meta.is_dir() {
            dirs += 1;
            let (sd, sf) = copy_dir_recursive(&src_path, &dst_path)?;
            dirs += sd;
            files += sf;
        } else if meta.is_file() {
            fs::copy(&src_path, &dst_path).with_context(|| {
                format!("파일 복사 실패: {} -> {}", src_path.display(), dst_path.display())
            })?;
            files += 1;
        }
    }

    Ok((dirs, files))
}

pub fn import_external_save(source_data_dir: &Path, target_data_dir: &Path) -> Result<String> {
    let source_saves = source_data_dir.join("7952987A").join("saves");
    if !source_saves.is_dir() {
        bail!("원본 세이브 경로를 찾을 수 없습니다: {}", source_saves.display());
    }

    if canonical_lower(source_data_dir) == canonical_lower(target_data_dir) {
        bail!("원본 경로와 대상 세이브 경로가 동일합니다.");
    }

    let target_parent = target_data_dir.join("7952987A");
    fs::create_dir_all(&target_parent)
        .with_context(|| format!("대상 상위 폴더 생성 실패: {}", target_parent.display()))?;

    let target_saves = target_parent.join("saves");
    let mut backup_note = String::new();

    if target_saves.exists() {
        let ts = system_time_to_epoch(SystemTime::now());
        let backup_dir = target_parent.join(format!("saves.backup.{ts}"));
        fs::rename(&target_saves, &backup_dir).with_context(|| {
            format!(
                "기존 세이브 백업 실패: {} -> {}",
                target_saves.display(),
                backup_dir.display()
            )
        })?;
        backup_note = format!(
            " (기존 세이브 백업: {})",
            backup_dir.file_name().unwrap_or_default().to_string_lossy()
        );
    }

    let (dirs, files) = copy_dir_recursive(&source_saves, &target_saves)?;
    Ok(format!(
        "외부 세이브 가져오기를 완료했어요 (폴더 {dirs}개, 파일 {files}개 복사){backup_note}"
    ))
}

#[derive(Debug, Clone, Serialize)]
pub struct ViseItem {
    pub name: String,
    pub enabled: bool,
    pub size: u64,
}

#[derive(Debug, Clone, Serialize)]
pub struct ViseState {
    pub found: bool,
    pub dir: String,
    pub enabled: bool,
    pub can_toggle: bool,
    pub plugins: Vec<ViseItem>,
    pub scripts: Vec<ViseItem>,
}

fn parse_vise_ini_dirs(vise_root: &Path) -> (String, String) {
    let mut plugins_dir = "plugins".to_string();
    let mut scripts_dir = "scripts".to_string();

    let Ok(content) = fs::read_to_string(vise_root.join("vise.ini")) else {
        return (plugins_dir, scripts_dir);
    };

    for raw_line in content.lines() {
        let line = raw_line.trim();
        if line.is_empty() || line.starts_with(';') || line.starts_with('#') || line.starts_with('[')
        {
            continue;
        }
        if let Some((k, v)) = line.split_once('=') {
            let key = k.trim().to_ascii_lowercase();
            let val = v
                .split([';', '#'])
                .next()
                .unwrap_or("")
                .trim()
                .trim_matches('"')
                .trim_matches('\'')
                .trim_start_matches("./")
                .trim_start_matches(".\\")
                .to_string();
            if val.is_empty() {
                continue;
            }
            if key == "plugins_dir" {
                plugins_dir = val;
            } else if key == "scripts_dir" {
                scripts_dir = val;
            }
        }
    }

    (plugins_dir, scripts_dir)
}

fn is_supported_vise_ext(name_lower: &str) -> bool {
    name_lower.ends_with(".dll")
        || name_lower.ends_with(".asi")
        || name_lower.ends_with(".lua")
        || name_lower.ends_with(".luau")
}

fn scan_vise_items(folder: &Path) -> Vec<ViseItem> {
    let mut items = Vec::new();
    let Ok(entries) = fs::read_dir(folder) else {
        return items;
    };

    for entry in entries.flatten() {
        let Ok(meta) = entry.metadata() else {
            continue;
        };
        if !meta.is_file() {
            continue;
        }
        let file_name = entry.file_name().to_string_lossy().to_string();
        let lower = file_name.to_ascii_lowercase();

        if let Some(stripped_lower) = lower.strip_suffix(".disabled") {
            if is_supported_vise_ext(stripped_lower) {
                let base_name = file_name[..file_name.len() - ".disabled".len()].to_string();
                items.push(ViseItem {
                    name: base_name,
                    enabled: false,
                    size: meta.len(),
                });
            }
        } else if is_supported_vise_ext(&lower) {
            items.push(ViseItem {
                name: file_name,
                enabled: true,
                size: meta.len(),
            });
        }
    }

    items.sort_by(|a, b| a.name.to_lowercase().cmp(&b.name.to_lowercase()));
    items
}

fn is_vise_root(dir: &Path) -> bool {
    if !dir.is_dir() {
        return false;
    }
    if dir.join("vise.ini").is_file() {
        return true;
    }
    let (p_dir, s_dir) = parse_vise_ini_dirs(dir);
    dir.join(p_dir).is_dir() && dir.join(s_dir).is_dir()
}

pub fn list_vise_state(vodka_dir: &Path, game_dir: Option<&Path>) -> ViseState {
    let mut candidates = vec![vodka_dir];
    if let Some(gd) = game_dir {
        candidates.push(gd);
    }

    let Some(root) = candidates.into_iter().find(|d| is_vise_root(d)) else {
        return ViseState {
            found: false,
            dir: String::new(),
            enabled: false,
            can_toggle: false,
            plugins: Vec::new(),
            scripts: Vec::new(),
        };
    };

    let version_on = root.join("version.dll").is_file();
    let version_off = root.join("version.dll.disabled").is_file();
    let dinput_on = root.join("dinput8.dll").is_file();
    let dinput_off = root.join("dinput8.dll.disabled").is_file();

    let (enabled, can_toggle) = if version_on || version_off {
        (version_on, true)
    } else if dinput_on || dinput_off {
        (dinput_on, true)
    } else {
        (false, false)
    };

    let (plugins_rel, scripts_rel) = parse_vise_ini_dirs(root);
    let plugins = scan_vise_items(&root.join(&plugins_rel));
    let scripts = scan_vise_items(&root.join(&scripts_rel));

    ViseState {
        found: true,
        dir: root.to_string_lossy().to_string(),
        enabled,
        can_toggle,
        plugins,
        scripts,
    }
}

pub fn toggle_vise(dir: &Path, enabled: bool) -> Result<String> {
    if !dir.is_dir() {
        bail!("VISE 폴더를 찾을 수 없습니다: {}", dir.display());
    }

    let dll_name = if dir.join("version.dll").is_file() || dir.join("version.dll.disabled").is_file()
    {
        "version.dll"
    } else if dir.join("dinput8.dll").is_file() || dir.join("dinput8.dll.disabled").is_file() {
        "dinput8.dll"
    } else {
        bail!("토글할 VISE 로더 DLL(version.dll / dinput8.dll)을 찾을 수 없습니다.");
    };

    let active_path = dir.join(dll_name);
    let disabled_path = dir.join(format!("{dll_name}.disabled"));

    if enabled {
        if active_path.is_file() {
            return Ok(format!("VISE 로더({dll_name})가 이미 활성화되어 있어요."));
        }
        if !disabled_path.is_file() {
            bail!("비활성화된 {dll_name} 파일을 찾을 수 없습니다.");
        }
        fs::rename(&disabled_path, &active_path)
            .with_context(|| format!("{dll_name} 활성화 실패"))?;
        Ok(format!("VISE 로더({dll_name})를 활성화했어요."))
    } else {
        if disabled_path.is_file() && !active_path.is_file() {
            return Ok(format!("VISE 로더({dll_name})가 이미 비활성화되어 있어요."));
        }
        if !active_path.is_file() {
            bail!("활성화된 {dll_name} 파일을 찾을 수 없습니다.");
        }
        fs::rename(&active_path, &disabled_path)
            .with_context(|| format!("{dll_name} 비활성화 실패"))?;
        Ok(format!("VISE 로더({dll_name})를 비활성화했어요."))
    }
}

fn validate_item_name(name: &str) -> Result<()> {
    if name.is_empty()
        || name.contains('/')
        || name.contains('\\')
        || name.contains("..")
        || name.contains('\0')
    {
        bail!("잘못된 파일 이름입니다: {name}");
    }
    let trimmed = name
        .strip_suffix(".disabled")
        .or_else(|| name.strip_suffix(".DISABLED"))
        .unwrap_or(name);
    if !is_supported_vise_ext(&trimmed.to_ascii_lowercase()) {
        bail!("지원하지 않는 VISE 항목 형식입니다: {name}");
    }
    Ok(())
}

pub fn toggle_vise_item(dir: &Path, kind: &str, name: &str, enabled: bool) -> Result<String> {
    validate_item_name(name)?;

    let (plugins_rel, scripts_rel) = parse_vise_ini_dirs(dir);
    let sub_dir = match kind {
        "plugins" | "plugin" => dir.join(plugins_rel),
        "scripts" | "script" => dir.join(scripts_rel),
        _ => bail!("알 수 없는 항목 유형입니다: {kind}"),
    };

    if !sub_dir.is_dir() {
        bail!("대상 폴더를 찾을 수 없습니다: {}", sub_dir.display());
    }

    let base_name = name
        .strip_suffix(".disabled")
        .or_else(|| name.strip_suffix(".DISABLED"))
        .unwrap_or(name);

    let active_path = sub_dir.join(base_name);
    let disabled_path = sub_dir.join(format!("{base_name}.disabled"));

    if enabled {
        if active_path.is_file() {
            return Ok(format!("'{base_name}' 항목이 이미 활성화되어 있어요."));
        }
        if !disabled_path.is_file() {
            return Err(anyhow!("비활성화된 '{base_name}' 파일을 찾을 수 없습니다."));
        }
        fs::rename(&disabled_path, &active_path)
            .with_context(|| format!("'{base_name}' 활성화 실패"))?;
        Ok(format!("'{base_name}' 항목을 활성화했어요."))
    } else {
        if disabled_path.is_file() && !active_path.is_file() {
            return Ok(format!("'{base_name}' 항목이 이미 비활성화되어 있어요."));
        }
        if !active_path.is_file() {
            return Err(anyhow!("활성화된 '{base_name}' 파일을 찾을 수 없습니다."));
        }
        fs::rename(&active_path, &disabled_path)
            .with_context(|| format!("'{base_name}' 비활성화 실패"))?;
        Ok(format!("'{base_name}' 항목을 비활성화했어요."))
    }
}
