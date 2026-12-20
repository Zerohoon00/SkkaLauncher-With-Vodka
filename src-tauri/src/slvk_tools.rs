use anyhow::{bail, Context, Result};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::fs::{self, File};
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::time::UNIX_EPOCH;
use zip::write::SimpleFileOptions;
use zip::{CompressionMethod, ZipWriter};

const SAFE_MODE_TARGETS: &[&str] = &["dxgi.dll", "d3d12.dll", "ReShade64.dll", "version.dll", "xinput1_4.dll"];
const CACHE_TARGETS: &[(&str, &str)] = &[
    ("shaders", "셰이더 캐시"),
    ("pipelines", "파이프라인 캐시"),
    ("dstorage", "DirectStorage 캐시"),
    ("images", "이미지 캐시"),
];
const SNAPSHOT_META_FILE: &str = "snapshots-meta.json";

#[derive(Debug, Serialize)]
pub struct NativeModInfo {
    pub name: String,
    pub rel_path: String,
    pub kind: String,
    pub size_bytes: u64,
    pub enabled: bool,
    pub is_host: bool,
    pub left_to_host: bool,
}

pub fn scan_native_mods(vodka_dir: &Path) -> Vec<NativeModInfo> {
    let mods_dir = vodka_dir.join("mods");
    if !mods_dir.is_dir() {
        return Vec::new();
    }

    let mut files = Vec::new();
    collect_files_recursive(&mods_dir, &mut files);

    let has_active_host = files.iter().any(|p| {
        p.file_name()
            .and_then(|n| n.to_str())
            .is_some_and(|n| n.eq_ignore_ascii_case("vicehook.dll"))
    });

    let mut results = Vec::new();
    for path in files {
        let Some(name_str) = path.file_name().and_then(|n| n.to_str()) else {
            continue;
        };
        let lower = name_str.to_ascii_lowercase();
        let (enabled, is_asi) = if lower.ends_with(".dll") {
            (true, false)
        } else if lower.ends_with(".asi") {
            (true, true)
        } else if lower.ends_with(".dll.disabled") {
            (false, false)
        } else if lower.ends_with(".asi.disabled") {
            (false, true)
        } else {
            continue;
        };

        let is_host = enabled && lower == "vicehook.dll";
        let left_to_host = has_active_host && is_asi;
        let kind = if left_to_host {
            "ViceHook 로드".to_string()
        } else {
            "네이티브 모드".to_string()
        };

        let rel_path = path
            .strip_prefix(vodka_dir)
            .unwrap_or(&path)
            .to_string_lossy()
            .replace('\\', "/");
        let size_bytes = fs::metadata(&path).map(|m| m.len()).unwrap_or(0);

        results.push(NativeModInfo {
            name: name_str.to_string(),
            rel_path,
            kind,
            size_bytes,
            enabled,
            is_host,
            left_to_host,
        });
    }

    results.sort_by(|a, b| {
        b.is_host
            .cmp(&a.is_host)
            .then_with(|| a.rel_path.to_ascii_lowercase().cmp(&b.rel_path.to_ascii_lowercase()))
    });
    results
}

pub fn auto_fix_diagnostics(
    vodka_dir: &Path,
    packages_dir: Option<&Path>,
) -> Result<Vec<String>> {
    let mut fixes = Vec::new();

    for (disabled_rel, enabled_rel) in [
        ("dxgi.dll.disabled", "dxgi.dll"),
        ("d3d12.dll.disabled", "d3d12.dll"),
        ("OptiScaler/plugins/MFGUnlocker.asi.disabled", "OptiScaler/plugins/MFGUnlocker.asi"),
        ("mfg/MFGUnlocker.dll.disabled", "mfg/MFGUnlocker.dll"),
        ("MFGUnlocker.asi.disabled", "MFGUnlocker.asi"),
        ("mods/MFGUnlocker.asi.disabled", "mods/MFGUnlocker.asi"),
    ] {
        let src = vodka_dir.join(disabled_rel);
        let dst = vodka_dir.join(enabled_rel);
        if src.is_file() && !dst.exists() {
            fs::rename(&src, &dst)
                .with_context(|| format!("재활성화 실패: {} -> {}", src.display(), dst.display()))?;
            fixes.push(format!("{disabled_rel} -> {enabled_rel} 재활성화"));
        }
    }

    let opti_ini = vodka_dir.join("OptiScaler.ini");
    if opti_ini.is_file() {
        fixes.extend(patch_optiscaler_ini(&opti_ini)?);
    }

    let ko_dst = vodka_dir
        .join("menyooStuff")
        .join("languages")
        .join("ko-KR.json");
    if !ko_dst.is_file() {
        let mut candidates = Vec::new();
        if let Some(pkg) = packages_dir {
            candidates.push(pkg.join("menyoo/menyooStuff/languages/ko-KR.json"));
            candidates.push(pkg.join("packages/menyoo/menyooStuff/languages/ko-KR.json"));
        }
        candidates.push(vodka_dir.join("packages/menyoo/menyooStuff/languages/ko-KR.json"));

        if let Some(parent) = ko_dst.parent() {
            fs::create_dir_all(parent)
                .with_context(|| format!("디렉터리 생성 실패: {}", parent.display()))?;
        }
        if let Some(ko_src) = candidates.into_iter().find(|p| p.is_file()) {
            fs::copy(&ko_src, &ko_dst).with_context(|| {
                format!("ko-KR.json 복구 실패: {} -> {}", ko_src.display(), ko_dst.display())
            })?;
            fixes.push("menyooStuff/languages/ko-KR.json 복구 완료".to_string());
        } else {
            fs::write(&ko_dst, crate::mods::EMBEDDED_MENYOO_KO_JSON)
                .with_context(|| format!("내장 ko-KR.json 복구 실패: {}", ko_dst.display()))?;
            fixes.push("menyooStuff/languages/ko-KR.json 내장 한글팩으로 복구 완료".to_string());
        }
    }

    Ok(fixes)
}

fn patch_optiscaler_ini(ini_path: &Path) -> Result<Vec<String>> {
    let raw = fs::read_to_string(ini_path)
        .with_context(|| format!("OptiScaler.ini 읽기 실패: {}", ini_path.display()))?;
    let line_ending = if raw.contains("\r\n") { "\r\n" } else { "\n" };
    let clean = raw.trim_start_matches('\u{feff}');

    let targets: [(&str, &str); 2] = [
        ("LoadAsiPlugins", "[Plugins]"),
        ("OverlayMenu", "[Menu]"),
    ];

    let mut lines: Vec<String> = clean.lines().map(ToString::to_string).collect();
    let mut found = [false; 2];
    let mut changed = Vec::new();

    for line in &mut lines {
        let trimmed = line.trim();
        if trimmed.is_empty()
            || trimmed.starts_with(';')
            || trimmed.starts_with('#')
            || trimmed.starts_with('[')
        {
            continue;
        }
        let mut replace_with: Option<String> = None;
        if let Some((k, v)) = trimmed.split_once('=') {
            let key = k.trim();
            let val = v.split([';', '#']).next().unwrap_or("").trim();
            for (i, (target_key, _)) in targets.iter().enumerate() {
                if key.eq_ignore_ascii_case(target_key) {
                    found[i] = true;
                    if !val.eq_ignore_ascii_case("true") {
                        replace_with = Some(format!("{target_key} = true"));
                        changed.push(format!("OptiScaler.ini: {target_key} = true 변경"));
                    }
                }
            }
        }
        if let Some(new_line) = replace_with {
            *line = new_line;
        }
    }

    for (i, (target_key, section)) in targets.iter().enumerate() {
        if !found[i] {
            if let Some(pos) = lines
                .iter()
                .position(|l| l.trim().eq_ignore_ascii_case(section))
            {
                lines.insert(pos + 1, format!("{target_key} = true"));
            } else {
                if lines.last().is_some_and(|l| !l.trim().is_empty()) {
                    lines.push(String::new());
                }
                lines.push((*section).to_string());
                lines.push(format!("{target_key} = true"));
            }
            changed.push(format!("OptiScaler.ini: {target_key} = true 추가"));
        }
    }

    if !changed.is_empty() {
        let mut out = lines.join(line_ending);
        out.push_str(line_ending);
        fs::write(ini_path, out)
            .with_context(|| format!("OptiScaler.ini 쓰기 실패: {}", ini_path.display()))?;
    }

    Ok(changed)
}

pub fn is_safe_mode_active(vodka_dir: &Path) -> bool {
    SAFE_MODE_TARGETS
        .iter()
        .any(|target| vodka_dir.join(format!("{target}.safe-bak")).exists())
}

pub fn enter_safe_mode(vodka_dir: &Path) -> Result<Vec<String>> {
    let mut actions = Vec::new();
    for target in SAFE_MODE_TARGETS {
        let src = vodka_dir.join(target);
        let bak = vodka_dir.join(format!("{target}.safe-bak"));
        if bak.exists() {
            continue;
        }
        if src.exists() {
            fs::rename(&src, &bak)
                .with_context(|| format!("안전 모드 전환 실패: {}", src.display()))?;
            actions.push(format!("{target} -> {target}.safe-bak"));
        }
    }
    Ok(actions)
}

pub fn restore_safe_mode(vodka_dir: &Path) -> Result<Vec<String>> {
    let mut actions = Vec::new();
    for target in SAFE_MODE_TARGETS {
        let dst = vodka_dir.join(target);
        let bak = vodka_dir.join(format!("{target}.safe-bak"));
        if bak.exists() {
            if dst.exists() {
                fs::remove_file(&dst)
                    .with_context(|| format!("기존 파일 삭제 실패: {}", dst.display()))?;
            }
            fs::rename(&bak, &dst)
                .with_context(|| format!("안전 모드 복원 실패: {}", bak.display()))?;
            actions.push(format!("{target}.safe-bak -> {target}"));
        }
    }
    Ok(actions)
}

#[derive(Debug, Serialize)]
pub struct CacheEntry {
    pub id: String,
    pub label: String,
    pub path: String,
    pub size_bytes: u64,
    pub file_count: usize,
}

pub fn get_cache_status(cache_dir: &Path) -> Vec<CacheEntry> {
    CACHE_TARGETS
        .iter()
        .map(|(id, label)| {
            let dir = cache_dir.join(id);
            let (size_bytes, file_count) = dir_stats(&dir);
            CacheEntry {
                id: (*id).to_string(),
                label: (*label).to_string(),
                path: dir.to_string_lossy().into_owned(),
                size_bytes,
                file_count,
            }
        })
        .collect()
}

pub fn clear_cache(cache_dir: &Path, ids: &[String]) -> Result<u64> {
    let mut freed_bytes = 0u64;
    for id in ids {
        if !CACHE_TARGETS.iter().any(|(valid, _)| *valid == id.as_str()) {
            continue;
        }
        let dir = cache_dir.join(id);
        if dir.is_dir() {
            freed_bytes += clear_dir_contents(&dir)?;
        }
    }
    Ok(freed_bytes)
}

pub fn backup_cache(cache_dir: &Path, dest_zip: &Path) -> Result<(usize, u64)> {
    if let Some(parent) = dest_zip.parent() {
        if !parent.as_os_str().is_empty() {
            fs::create_dir_all(parent)
                .with_context(|| format!("백업 폴더 생성 실패: {}", parent.display()))?;
        }
    }

    let file = File::create(dest_zip)
        .with_context(|| format!("백업 ZIP 생성 실패: {}", dest_zip.display()))?;
    let mut zip = ZipWriter::new(file);
    let options = SimpleFileOptions::default().compression_method(CompressionMethod::Deflated);

    let mut file_count = 0usize;
    let mut raw_bytes = 0u64;

    for folder in ["shaders", "pipelines"] {
        let sub_dir = cache_dir.join(folder);
        if !sub_dir.is_dir() {
            continue;
        }
        let mut files = Vec::new();
        collect_files_recursive(&sub_dir, &mut files);
        for path in files {
            let rel = path
                .strip_prefix(cache_dir)
                .unwrap_or(&path)
                .to_string_lossy()
                .replace('\\', "/");
            zip.start_file(&rel, options)
                .with_context(|| format!("ZIP 엔트리 생성 실패: {rel}"))?;
            let mut src = File::open(&path)
                .with_context(|| format!("캐시 파일 열기 실패: {}", path.display()))?;
            raw_bytes += io::copy(&mut src, &mut zip)?;
            file_count += 1;
        }
    }

    let out_file = zip.finish().context("백업 ZIP 마무리 실패")?;
    let archive_bytes = if file_count == 0 {
        0
    } else {
        out_file.metadata().map(|m| m.len()).unwrap_or(raw_bytes)
    };
    Ok((file_count, archive_bytes))
}

#[derive(Debug, Default, Clone, Serialize, Deserialize)]
pub struct SnapshotMeta {
    #[serde(default)]
    pub pinned: bool,
    #[serde(default)]
    pub memo: String,
}

#[derive(Debug, Serialize)]
pub struct SnapshotItem {
    pub file_name: String,
    pub full_path: String,
    pub size_bytes: u64,
    pub modified_secs: u64,
    pub pinned: bool,
    pub memo: String,
}

pub fn list_snapshots(snap_dir: &Path) -> Vec<SnapshotItem> {
    if !snap_dir.is_dir() {
        return Vec::new();
    }

    let meta_map = load_snapshot_meta_map(snap_dir);
    let mut items = Vec::new();

    if let Ok(entries) = fs::read_dir(snap_dir) {
        for entry in entries.flatten() {
            let path = entry.path();
            if !path.is_file() {
                continue;
            }
            let Some(file_name) = path.file_name().and_then(|n| n.to_str()) else {
                continue;
            };
            if !file_name.to_ascii_lowercase().ends_with(".zip") {
                continue;
            }

            let metadata = fs::metadata(&path).ok();
            let size_bytes = metadata.as_ref().map(|m| m.len()).unwrap_or(0);
            let modified_secs = metadata
                .as_ref()
                .and_then(|m| m.modified().ok())
                .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
                .map(|d| d.as_secs())
                .unwrap_or(0);

            let meta = meta_map.get(file_name).cloned().unwrap_or_default();
            items.push(SnapshotItem {
                file_name: file_name.to_string(),
                full_path: path.to_string_lossy().into_owned(),
                size_bytes,
                modified_secs,
                pinned: meta.pinned,
                memo: meta.memo,
            });
        }
    }

    items.sort_by(|a, b| {
        b.modified_secs
            .cmp(&a.modified_secs)
            .then_with(|| a.file_name.cmp(&b.file_name))
    });
    items
}

pub fn update_snapshot_meta(
    snap_dir: &Path,
    file_name: &str,
    pinned: bool,
    memo: String,
) -> Result<()> {
    validate_file_name(file_name)?;
    fs::create_dir_all(snap_dir)
        .with_context(|| format!("스냅샷 폴더 생성 실패: {}", snap_dir.display()))?;

    let mut meta_map = load_snapshot_meta_map(snap_dir);
    if !pinned && memo.trim().is_empty() {
        meta_map.remove(file_name);
    } else {
        meta_map.insert(file_name.to_string(), SnapshotMeta { pinned, memo });
    }
    save_snapshot_meta_map(snap_dir, &meta_map)
}

pub fn delete_snapshot(snap_dir: &Path, file_name: &str) -> Result<()> {
    validate_file_name(file_name)?;
    let mut meta_map = load_snapshot_meta_map(snap_dir);
    if meta_map.get(file_name).is_some_and(|m| m.pinned) {
        bail!("핀 고정된 스냅샷은 삭제할 수 없습니다: {file_name}");
    }

    let target = snap_dir.join(file_name);
    if !target.is_file() {
        bail!("스냅샷 파일을 찾을 수 없습니다: {file_name}");
    }
    fs::remove_file(&target)
        .with_context(|| format!("스냅샷 삭제 실패: {}", target.display()))?;

    if meta_map.remove(file_name).is_some() {
        save_snapshot_meta_map(snap_dir, &meta_map)?;
    }
    Ok(())
}

fn load_snapshot_meta_map(snap_dir: &Path) -> BTreeMap<String, SnapshotMeta> {
    let meta_path = snap_dir.join(SNAPSHOT_META_FILE);
    fs::read_to_string(&meta_path)
        .ok()
        .and_then(|s| serde_json::from_str(s.trim_start_matches('\u{feff}')).ok())
        .unwrap_or_default()
}

fn save_snapshot_meta_map(
    snap_dir: &Path,
    meta_map: &BTreeMap<String, SnapshotMeta>,
) -> Result<()> {
    let meta_path = snap_dir.join(SNAPSHOT_META_FILE);
    let json = serde_json::to_string_pretty(meta_map).context("스냅샷 메타 직렬화 실패")?;
    fs::write(&meta_path, json)
        .with_context(|| format!("스냅샷 메타 저장 실패: {}", meta_path.display()))?;
    Ok(())
}

#[derive(Debug, Serialize)]
pub struct CrashSummary {
    pub has_crash: bool,
    pub dump_count: usize,
    pub recent_lines: Vec<String>,
}

pub fn detect_crashes(vodka_dir: &Path, data_dir: &Path) -> CrashSummary {
    let mut dump_count = 0usize;
    if let Ok(entries) = fs::read_dir(vodka_dir) {
        for entry in entries.flatten() {
            let path = entry.path();
            if path.is_file()
                && path
                    .file_name()
                    .and_then(|n| n.to_str())
                    .is_some_and(|n| n.to_ascii_lowercase().ends_with(".fault.dmp"))
            {
                dump_count += 1;
            }
        }
    }

    let mut recent_lines = Vec::new();
    for log_name in ["crashes.log", "stalls.log"] {
        let log_path = data_dir.join(log_name);
        if !log_path.is_file() {
            continue;
        }
        if let Ok(bytes) = fs::read(&log_path) {
            let text = String::from_utf8_lossy(&bytes);
            let lines: Vec<&str> = text
                .lines()
                .map(str::trim)
                .filter(|l| !l.is_empty())
                .collect();
            let start = lines.len().saturating_sub(10);
            for line in &lines[start..] {
                recent_lines.push(format!("[{log_name}] {}", mask_username(line)));
            }
        }
    }

    CrashSummary {
        has_crash: dump_count > 0 || !recent_lines.is_empty(),
        dump_count,
        recent_lines,
    }
}

pub fn mask_username(text: &str) -> String {
    let user = std::env::var("USERNAME")
        .or_else(|_| std::env::var("USER"))
        .unwrap_or_default();
    if user.is_empty() {
        return text.to_string();
    }
    if !user.is_ascii() {
        return text.replace(&user, "<USER>");
    }

    let ulen = user.len();
    let mut out = String::with_capacity(text.len());
    let mut idx = 0;
    while idx < text.len() {
        if idx + ulen <= text.len()
            && text.is_char_boundary(idx + ulen)
            && text[idx..idx + ulen].eq_ignore_ascii_case(&user)
        {
            out.push_str("<USER>");
            idx += ulen;
        } else if let Some(ch) = text[idx..].chars().next() {
            out.push(ch);
            idx += ch.len_utf8();
        } else {
            break;
        }
    }
    out
}

pub fn create_diag_bundle(
    vodka_dir: &Path,
    data_dir: &Path,
    dest_zip: &Path,
) -> Result<usize> {
    if let Some(parent) = dest_zip.parent() {
        if !parent.as_os_str().is_empty() {
            fs::create_dir_all(parent)
                .with_context(|| format!("진단 번들 폴더 생성 실패: {}", parent.display()))?;
        }
    }

    let file = File::create(dest_zip)
        .with_context(|| format!("진단 번들 ZIP 생성 실패: {}", dest_zip.display()))?;
    let mut zip = ZipWriter::new(file);
    let options = SimpleFileOptions::default().compression_method(CompressionMethod::Deflated);

    let targets: [(&str, [&Path; 2]); 6] = [
        ("OptiScaler.log", [vodka_dir, data_dir]),
        ("menyooStuff/menyoo_proxy.log", [vodka_dir, data_dir]),
        ("OptiScaler.ini", [vodka_dir, data_dir]),
        ("menyooStuff/menyooConfig.ini", [vodka_dir, data_dir]),
        ("crashes.log", [data_dir, vodka_dir]),
        ("stalls.log", [data_dir, vodka_dir]),
    ];

    let mut count = 0usize;
    for (rel_name, roots) in targets {
        let Some(src_path) = roots.iter().map(|r| r.join(rel_name)).find(|p| p.is_file()) else {
            continue;
        };
        let bytes = fs::read(&src_path)
            .with_context(|| format!("진단 파일 읽기 실패: {}", src_path.display()))?;
        let masked = mask_username(&String::from_utf8_lossy(&bytes));
        zip.start_file(rel_name, options)
            .with_context(|| format!("ZIP 엔트리 생성 실패: {rel_name}"))?;
        zip.write_all(masked.as_bytes())?;
        count += 1;
    }

    zip.finish().context("진단 번들 ZIP 마무리 실패")?;
    Ok(count)
}

fn collect_files_recursive(dir: &Path, out: &mut Vec<PathBuf>) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            collect_files_recursive(&path, out);
        } else if path.is_file() {
            out.push(path);
        }
    }
}

fn dir_stats(dir: &Path) -> (u64, usize) {
    if !dir.is_dir() {
        return (0, 0);
    }
    let mut files = Vec::new();
    collect_files_recursive(dir, &mut files);
    let size_bytes = files
        .iter()
        .filter_map(|p| fs::metadata(p).ok())
        .map(|m| m.len())
        .sum();
    (size_bytes, files.len())
}

fn clear_dir_contents(dir: &Path) -> Result<u64> {
    let mut freed = 0u64;
    let entries = fs::read_dir(dir)
        .with_context(|| format!("캐시 폴더 읽기 실패: {}", dir.display()))?;
    for entry in entries {
        let entry = entry?;
        let path = entry.path();
        if path.is_dir() {
            freed += clear_dir_contents(&path)?;
            let _ = fs::remove_dir(&path);
        } else if path.is_file() {
            let len = fs::metadata(&path).map(|m| m.len()).unwrap_or(0);
            fs::remove_file(&path)
                .with_context(|| format!("캐시 파일 삭제 실패: {}", path.display()))?;
            freed += len;
        }
    }
    Ok(freed)
}

fn validate_file_name(file_name: &str) -> Result<()> {
    if file_name.is_empty()
        || file_name.contains('/')
        || file_name.contains('\\')
        || file_name.contains("..")
    {
        bail!("잘못된 파일 이름입니다: {file_name}");
    }
    Ok(())
}
