use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::time::UNIX_EPOCH;

#[cfg(windows)]
use std::os::windows::process::CommandExt;
#[cfg(windows)]
use std::process::Command;

#[cfg(windows)]
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct IniOption {
    pub section: String,
    pub key: String,
    pub value: String,
    pub choices: Vec<String>,
    pub description: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct GraphicsPreset {
    pub version: u32,
    pub launch: serde_json::Value,
    pub settings_ini: BTreeMap<String, String>,
}

pub fn strip_bom(s: &str) -> &str {
    s.strip_prefix('\u{feff}').unwrap_or(s)
}

pub fn load_settings_ini(path: &Path) -> Result<Vec<IniOption>> {
    let raw = fs::read_to_string(path)
        .with_context(|| format!("Failed to read settings.ini: {}", path.display()))?;
    let content = strip_bom(&raw);

    let mut options = Vec::new();
    let mut current_section = String::new();
    let mut pending_comments: Vec<String> = Vec::new();

    for line in content.lines() {
        let trimmed = line.trim();

        if trimmed.is_empty() {
            pending_comments.clear();
            continue;
        }

        if let Some(comment) = strip_comment_prefix(trimmed) {
            pending_comments.push(comment.to_string());
            continue;
        }

        if let Some(section) = parse_section_header(trimmed) {
            current_section = section.to_string();
            pending_comments.clear();
            continue;
        }

        if let Some((raw_key, raw_rest)) = trimmed.split_once('=') {
            let key = raw_key.trim();
            if key.is_empty() {
                pending_comments.clear();
                continue;
            }

            let (value, inline_comment) = split_value_and_inline_comment(raw_rest);
            if let Some(ic) = inline_comment {
                if !ic.is_empty() {
                    pending_comments.push(ic.to_string());
                }
            }

            let description = pending_comments.join("\n");
            let mut choices = extract_choices_from_description(&description);
            if choices.is_empty() {
                choices = known_choices(key);
            }

            options.push(IniOption {
                section: current_section.clone(),
                key: key.to_string(),
                value: value.to_string(),
                choices,
                description,
            });
            pending_comments.clear();
        } else {
            pending_comments.clear();
        }
    }

    Ok(options)
}

pub fn save_settings_ini(path: &Path, values: &BTreeMap<String, String>) -> Result<()> {
    let existing = if path.exists() {
        let mut bak_os = path.as_os_str().to_os_string();
        bak_os.push(".skka.bak");
        let bak_path = PathBuf::from(bak_os);
        fs::copy(path, &bak_path)
            .with_context(|| format!("Failed to create backup: {}", bak_path.display()))?;

        fs::read_to_string(path)
            .with_context(|| format!("Failed to read existing settings.ini: {}", path.display()))?
    } else {
        if let Some(parent) = path.parent() {
            if !parent.as_os_str().is_empty() {
                fs::create_dir_all(parent).with_context(|| {
                    format!("Failed to create parent directory: {}", parent.display())
                })?;
            }
        }
        String::new()
    };

    let newline = if existing.contains("\r\n") { "\r\n" } else { "\n" };
    let content = strip_bom(&existing);

    let lower_lookup: BTreeMap<String, (&String, &String)> = values
        .iter()
        .map(|(k, v)| (k.to_ascii_lowercase(), (k, v)))
        .collect();

    let mut written_keys: HashSet<String> = HashSet::new();
    let mut output_lines: Vec<String> = Vec::new();
    let mut current_section = String::new();
    let mut picture_insert_idx: Option<usize> = None;

    for line in content.lines() {
        let trimmed = line.trim();

        if let Some(section) = parse_section_header(trimmed) {
            current_section = section.to_ascii_lowercase();
            output_lines.push(line.to_string());
            if current_section == "picture" {
                picture_insert_idx = Some(output_lines.len());
            }
            continue;
        }

        if !trimmed.is_empty() && strip_comment_prefix(trimmed).is_none() {
            if let Some((raw_key, raw_rest)) = line.split_once('=') {
                let key_trimmed = raw_key.trim();
                let key_lower = key_trimmed.to_ascii_lowercase();

                if let Some((orig_key, new_val)) = values
                    .get_key_value(key_trimmed)
                    .or_else(|| lower_lookup.get(&key_lower).copied())
                {
                    let indent_len = line.len() - line.trim_start().len();
                    let indent = &line[..indent_len];
                    let inline_tail = extract_raw_inline_comment(raw_rest);
                    let updated = match inline_tail {
                        Some(tail) => format!("{indent}{key_trimmed} = {new_val} {tail}"),
                        None => format!("{indent}{key_trimmed} = {new_val}"),
                    };
                    output_lines.push(updated);
                    written_keys.insert(orig_key.clone());

                    if current_section == "picture" {
                        picture_insert_idx = Some(output_lines.len());
                    }
                    continue;
                }
            }
        }

        output_lines.push(line.to_string());
        if current_section == "picture" && !trimmed.is_empty() {
            picture_insert_idx = Some(output_lines.len());
        }
    }

    let mut unwritten_picture: Vec<String> = Vec::new();
    let mut unwritten_untested: Vec<String> = Vec::new();
    for (k, v) in values {
        if written_keys.contains(k) {
            continue;
        }
        let line = format!("{k} = {v}");
        if is_untested_key(k) {
            unwritten_untested.push(line);
        } else {
            unwritten_picture.push(line);
        }
    }

    if !unwritten_picture.is_empty() {
        if let Some(idx) = picture_insert_idx {
            for (offset, entry) in unwritten_picture.into_iter().enumerate() {
                output_lines.insert(idx + offset, entry);
            }
        } else {
            if let Some(last) = output_lines.last() {
                if !last.trim().is_empty() {
                    output_lines.push(String::new());
                }
            }
            output_lines.push("[picture]".to_string());
            output_lines.extend(unwritten_picture);
        }
    }

    if !unwritten_untested.is_empty() {
        if let Some(pos) = output_lines
            .iter()
            .rposition(|l| l.trim().eq_ignore_ascii_case("[untested]"))
        {
            let end = output_lines[pos + 1..]
                .iter()
                .position(|l| l.trim_start().starts_with('['))
                .map_or(output_lines.len(), |n| pos + 1 + n);
            for (offset, entry) in unwritten_untested.into_iter().enumerate() {
                output_lines.insert(end + offset, entry);
            }
        } else {
            if let Some(last) = output_lines.last() {
                if !last.trim().is_empty() {
                    output_lines.push(String::new());
                }
            }
            output_lines.push("[untested]".to_string());
            output_lines.extend(unwritten_untested);
        }
    }

    let mut result = output_lines.join(newline);
    if !result.is_empty() {
        result.push_str(newline);
    }

    fs::write(path, result)
        .with_context(|| format!("Failed to write settings.ini: {}", path.display()))?;

    Ok(())
}

fn is_managed_setting_key(key: &str) -> bool {
    matches!(
        key.to_ascii_lowercase().as_str(),
        "resolution"
            | "display_mode"
            | "hdr"
            | "hdr_peak_brightness"
            | "hdr_black_level"
            | "hdr_brightness"
            | "hdr_paper_white"
            | "frame_rate"
            | "upscaler"
            | "upscaler_mode"
            | "upscaler_sharpening"
            | "upscaler_sharpener"
            | "ray_reconstruction"
            | "neural_rendering"
            | "neural_rendering_scale"
            | "frame_generation"
            | "frame_generator"
            | "reflex"
            | "frame_warp"
            | "frame_warp_reach"
            | "texture_detail"
            | "depth_of_field"
            | "first_person"
            | "first_person_fov"
            | "vignette"
            | "aim_vignette"
            | "dark_edges"
            | "heat_haze"
            | "draw_scale"
            | "crowd_density"
            | "traffic_density"
            | "scaling_mode"
            | "taa"
            | "motion_blur"
            | "motion_blur_limit"
            | "motion_blur_scale"
            | "gamma"
            | "sync_interval"
            | "rain_fix"
            | "panel_scale"
            | "perf_alerts"
            | "left_stick_sensitivity"
            | "left_stick_curve"
            | "right_stick_sensitivity"
            | "right_stick_curve"
            | "desired_fps"
            | "directional_shadow_quality"
            | "global_illumination_quality"
            | "graphics_quality_preset"
            | "lighting_quality"
            | "local_shadow_quality"
            | "mirror_quality"
            | "particle_quality"
            | "reflection_quality"
            | "subsurface_scatter_quality"
            | "tessellation"
            | "texture_quality"
            | "volumetrics_quality"
            | "water_quality"
            | "async_compute_enabled"
            | "alpha_transmission"
            | "bvh_quality"
            | "damage_models_enabled"
            | "decal_quality"
            | "decoration_resolution_shift"
            | "deepsurface_quality"
            | "directional_screen_space_shadow_quality"
            | "fur_display_quality"
            | "grass_lod"
            | "hair_gpu_memory_budget"
            | "hair_simulation_quality"
            | "lod_scale"
            | "tex_lod_scale_global"
            | "tex_lod_scale_mat_high"
            | "tex_lod_scale_mat_med"
            | "tex_lod_scale_mat_low"
            | "tex_lod_scale_buildings"
            | "tex_lod_scale_objects"
            | "tex_lod_scale_hd"
            | "tex_lod_scale_orphan_hd"
            | "tex_lod_scale_lod"
            | "tex_lod_scale_slod1"
            | "tex_lod_scale_slod2"
            | "tex_lod_scale_slod3"
            | "tex_lod_scale_slod4"
            | "small_cull_threshold"
            | "max_tex_upgrades_per_frame"
            | "texture_streaming_quality"
            | "lens_flares_screen_res_div_exponent"
            | "ped_max_texture_quality"
            | "ped_prop_max_texture_quality"
            | "pom_quality"
            | "rt_directional_shadows"
            | "rt_local_shadows"
            | "rt_lod_light_shadows"
            | "rt_dynamic_shadows"
            | "shadow_alpha_shadow_quality"
            | "shadow_alpha_tinted_shadows"
            | "shadow_grass_shadows"
            | "shadow_long_shadows"
            | "shadow_particle_shadows"
            | "shadow_soft_shadows"
            | "sharpen_intensity"
            | "ssro_sample_count"
            | "transfer_queues_enabled"
            | "tree_quality"
            | "tree_tessellation_enabled"
            | "imposter_quality"
            | "vehicle_lod_bias"
            | "vehicle_max_texture_quality"
            | "vehicle_hd_count"
            | "volumetrics_lighting_quality"
            | "volumetrics_raymarch_resolution_unclamped"
            | "water_lighting_quality"
            | "water_reflection_res_x"
            | "water_reflection_res_y"
            | "water_reflection_ssr"
            | "water_simulation_quality"
            | "water_surface_wave_sim_quality"
            | "water_tessellation_quality"
            | "weapon_max_texture_quality"
            | "world_height_shadow_quality"
            | "map_msaa"
            | "vrs_enabled"
            | "timecycle_quality"
            | "manual_mip_bias"
    )
}

/// Apply a profile's settings snapshot: updates provided keys, removes omitted managed keys,
/// and preserves comments and unknown/custom lines (VODKA v0.8.1 settings::apply_profile parity).
pub fn apply_profile_settings(path: &Path, values: &BTreeMap<String, String>) -> Result<()> {
    let existing = if path.exists() {
        let mut bak_os = path.as_os_str().to_os_string();
        bak_os.push(".skka.bak");
        let _ = fs::copy(path, PathBuf::from(bak_os));
        fs::read_to_string(path)
            .with_context(|| format!("Failed to read settings.ini: {}", path.display()))?
    } else {
        if let Some(parent) = path.parent() {
            if !parent.as_os_str().is_empty() {
                fs::create_dir_all(parent)?;
            }
        }
        String::new()
    };

    let newline = if existing.contains("\r\n") { "\r\n" } else { "\n" };
    let content = strip_bom(&existing);
    let mut kept_lines: Vec<String> = Vec::new();
    let mut seen_lower: HashSet<String> = HashSet::new();
    let mut lower_lookup: BTreeMap<String, (&String, &String)> = BTreeMap::new();
    for (k, v) in values {
        let trimmed = v.trim();
        if !trimmed.is_empty() && !trimmed.eq_ignore_ascii_case("default") {
            lower_lookup.insert(k.to_ascii_lowercase(), (k, v));
        }
    }

    for line in content.lines() {
        let trimmed = line.trim();
        if !trimmed.is_empty() && strip_comment_prefix(trimmed).is_none() && parse_section_header(trimmed).is_none() {
            if let Some((raw_key, raw_rest)) = line.split_once('=') {
                let key_trimmed = raw_key.trim();
                let key_lower = key_trimmed.to_ascii_lowercase();
                if let Some((_, new_val)) = lower_lookup.get(&key_lower) {
                    let indent_len = line.len() - line.trim_start().len();
                    let indent = &line[..indent_len];
                    let inline_tail = extract_raw_inline_comment(raw_rest);
                    let updated = match inline_tail {
                        Some(tail) => format!("{indent}{key_trimmed} = {new_val} {tail}"),
                        None => format!("{indent}{key_trimmed} = {new_val}"),
                    };
                    kept_lines.push(updated);
                    seen_lower.insert(key_lower);
                    continue;
                }
                if is_managed_setting_key(&key_lower) {
                    if let Some(tail) = extract_raw_inline_comment(raw_rest) {
                        let indent_len = line.len() - line.trim_start().len();
                        kept_lines.push(format!("{}{tail}", &line[..indent_len]));
                    }
                    continue;
                }
            }
        }
        kept_lines.push(line.to_string());
    }

    let mut add_picture: Vec<String> = Vec::new();
    let mut add_untested: Vec<String> = Vec::new();
    for (lower, (k, v)) in &lower_lookup {
        if seen_lower.contains(lower) {
            continue;
        }
        let entry = format!("{k} = {v}");
        if is_untested_key(k) {
            add_untested.push(entry);
        } else {
            add_picture.push(entry);
        }
    }

    for (header, additions) in [("[picture]", add_picture), ("[untested]", add_untested)] {
        if additions.is_empty() {
            continue;
        }
        if let Some(pos) = kept_lines
            .iter()
            .rposition(|l| l.trim().eq_ignore_ascii_case(header))
        {
            let end = kept_lines[pos + 1..]
                .iter()
                .position(|l| l.trim_start().starts_with('['))
                .map_or(kept_lines.len(), |n| pos + 1 + n);
            for (offset, entry) in additions.into_iter().enumerate() {
                kept_lines.insert(end + offset, entry);
            }
        } else {
            if let Some(last) = kept_lines.last() {
                if !last.trim().is_empty() {
                    kept_lines.push(String::new());
                }
            }
            kept_lines.push(header.to_string());
            kept_lines.extend(additions);
        }
    }

    let mut result = kept_lines.join(newline);
    if !result.is_empty() {
        result.push_str(newline);
    }
    fs::write(path, result)
        .with_context(|| format!("Failed to write settings.ini: {}", path.display()))?;
    Ok(())
}

pub fn is_vodka_launcher_running() -> bool {
    #[cfg(windows)]
    {
        let output = Command::new("tasklist")
            .args(["/FI", "IMAGENAME eq vodka-launcher.exe", "/NH"])
            .creation_flags(CREATE_NO_WINDOW)
            .output();

        match output {
            Ok(out) if out.status.success() => {
                let stdout = String::from_utf8_lossy(&out.stdout);
                stdout.to_ascii_lowercase().contains("vodka-launcher.exe")
            }
            _ => false,
        }
    }

    #[cfg(not(windows))]
    {
        false
    }
}

pub fn export_graphics_preset(
    dest_path: &Path,
    launch: &serde_json::Value,
    ini_path: &Path,
) -> Result<()> {
    let settings_ini = if ini_path.exists() {
        load_settings_ini(ini_path)?
            .into_iter()
            .map(|opt| (opt.key, opt.value))
            .collect()
    } else {
        BTreeMap::new()
    };

    let preset = GraphicsPreset {
        version: 1,
        launch: launch.clone(),
        settings_ini,
    };

    if let Some(parent) = dest_path.parent() {
        if !parent.as_os_str().is_empty() {
            fs::create_dir_all(parent).with_context(|| {
                format!("Failed to create preset directory: {}", parent.display())
            })?;
        }
    }

    let json =
        serde_json::to_string_pretty(&preset).context("Failed to serialize graphics preset")?;
    fs::write(dest_path, json)
        .with_context(|| format!("Failed to write graphics preset: {}", dest_path.display()))?;

    Ok(())
}

pub fn import_graphics_preset(src_path: &Path) -> Result<GraphicsPreset> {
    let raw = fs::read_to_string(src_path)
        .with_context(|| format!("Failed to read graphics preset: {}", src_path.display()))?;
    let content = strip_bom(&raw);
    let preset: GraphicsPreset = serde_json::from_str(content)
        .with_context(|| format!("Failed to parse graphics preset: {}", src_path.display()))?;
    Ok(preset)
}

fn strip_comment_prefix(trimmed: &str) -> Option<&str> {
    if let Some(rest) = trimmed.strip_prefix(';') {
        Some(rest.trim())
    } else if let Some(rest) = trimmed.strip_prefix('#') {
        Some(rest.trim())
    } else {
        None
    }
}

fn parse_section_header(trimmed: &str) -> Option<&str> {
    let inner = trimmed.strip_prefix('[')?.strip_suffix(']')?.trim();
    if inner.is_empty() {
        None
    } else {
        Some(inner)
    }
}

fn split_value_and_inline_comment(raw_rest: &str) -> (&str, Option<&str>) {
    if let Some(idx) = find_inline_comment_start(raw_rest) {
        let val = raw_rest[..idx].trim();
        let comment = raw_rest[idx + 1..].trim();
        (val, Some(comment))
    } else {
        (raw_rest.trim(), None)
    }
}

fn extract_raw_inline_comment(raw_rest: &str) -> Option<&str> {
    let idx = find_inline_comment_start(raw_rest)?;
    Some(raw_rest[idx..].trim_end())
}

fn find_inline_comment_start(s: &str) -> Option<usize> {
    let bytes = s.as_bytes();
    for (i, &b) in bytes.iter().enumerate() {
        if (b == b';' || b == b'#') && i > 0 && bytes[i - 1].is_ascii_whitespace() {
            return Some(i);
        }
    }
    None
}

fn extract_choices_from_description(description: &str) -> Vec<String> {
    for line in description.lines() {
        if line.contains('|') {
            let segment = extract_choice_segment(line);
            let parsed = split_and_clean_choices(segment, '|');
            if parsed.len() >= 2 {
                return parsed;
            }
        }
    }

    for line in description.lines() {
        let lower = line.to_ascii_lowercase();
        if let Some(after_colon) = extract_labeled_list(line, &lower) {
            let delim = if after_colon.contains(',') { ',' } else { ' ' };
            let parsed = split_and_clean_choices(after_colon, delim);
            if parsed.len() >= 2 {
                return parsed;
            }
        }

        if let Some(inner) = extract_parenthesized_or_bracketed(line) {
            if inner.contains(',') {
                let parsed = split_and_clean_choices(inner, ',');
                if parsed.len() >= 2 {
                    return parsed;
                }
            }
        }
    }

    Vec::new()
}

fn extract_choice_segment(line: &str) -> &str {
    if let Some(inner) = extract_parenthesized_or_bracketed(line) {
        if inner.contains('|') {
            return inner;
        }
    }
    if let Some((_, right)) = line.split_once(':') {
        if right.contains('|') {
            return right;
        }
    }
    line
}

fn extract_labeled_list<'a>(line: &'a str, lower: &str) -> Option<&'a str> {
    const LABELS: [&str; 4] = ["options:", "choices:", "values:", "valid:"];
    for label in LABELS {
        if let Some(idx) = lower.find(label) {
            return Some(line[idx + label.len()..].trim());
        }
    }
    None
}

fn extract_parenthesized_or_bracketed(line: &str) -> Option<&str> {
    for (open, close) in [('(', ')'), ('[', ']')] {
        if let Some(start) = line.find(open) {
            if let Some(rel_end) = line[start + 1..].find(close) {
                return Some(&line[start + 1..start + 1 + rel_end]);
            }
        }
    }
    None
}

fn split_and_clean_choices(segment: &str, delim: char) -> Vec<String> {
    let mut seen = HashSet::new();
    let mut out = Vec::new();

    for raw in segment.split(delim) {
        let token = raw
            .trim()
            .trim_matches(|c: char| matches!(c, '(' | ')' | '[' | ']' | '"' | '\'' | '.'));
        if token.is_empty() || token.len() > 32 || token.contains(' ') {
            continue;
        }
        let key = token.to_ascii_lowercase();
        if seen.insert(key) {
            out.push(token.to_string());
        }
    }

    out
}

/// `settings.ini` 마지막 수정 시각(UNIX Epoch ms) 반환 (파일 없음/오류 시 0)
pub fn get_settings_ini_mtime(path: &Path) -> u64 {
    fs::metadata(path)
        .and_then(|meta| meta.modified())
        .ok()
        .and_then(|mtime| mtime.duration_since(UNIX_EPOCH).ok())
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

fn is_untested_key(key: &str) -> bool {
    matches!(
        key.to_ascii_lowercase().as_str(),
        "desired_fps"
            | "directional_shadow_quality"
            | "global_illumination_quality"
            | "graphics_quality_preset"
            | "lighting_quality"
            | "local_shadow_quality"
            | "mirror_quality"
            | "particle_quality"
            | "reflection_quality"
            | "subsurface_scatter_quality"
            | "tessellation"
            | "texture_quality"
            | "volumetrics_quality"
            | "water_quality"
            | "async_compute_enabled"
            | "alpha_transmission"
            | "bvh_quality"
            | "damage_models_enabled"
            | "decal_quality"
            | "decoration_resolution_shift"
            | "deepsurface_quality"
            | "directional_screen_space_shadow_quality"
            | "fur_display_quality"
            | "grass_lod"
            | "hair_gpu_memory_budget"
            | "hair_simulation_quality"
            | "lod_scale"
            | "tex_lod_scale_global"
            | "tex_lod_scale_mat_high"
            | "tex_lod_scale_mat_med"
            | "tex_lod_scale_mat_low"
            | "tex_lod_scale_buildings"
            | "tex_lod_scale_objects"
            | "tex_lod_scale_hd"
            | "tex_lod_scale_orphan_hd"
            | "tex_lod_scale_lod"
            | "tex_lod_scale_slod1"
            | "tex_lod_scale_slod2"
            | "tex_lod_scale_slod3"
            | "tex_lod_scale_slod4"
            | "small_cull_threshold"
            | "max_tex_upgrades_per_frame"
            | "texture_streaming_quality"
            | "lens_flares_screen_res_div_exponent"
            | "ped_max_texture_quality"
            | "ped_prop_max_texture_quality"
            | "pom_quality"
            | "rt_directional_shadows"
            | "rt_local_shadows"
            | "rt_lod_light_shadows"
            | "rt_dynamic_shadows"
            | "shadow_alpha_shadow_quality"
            | "shadow_alpha_tinted_shadows"
            | "shadow_grass_shadows"
            | "shadow_long_shadows"
            | "shadow_particle_shadows"
            | "shadow_soft_shadows"
            | "sharpen_intensity"
            | "ssro_sample_count"
            | "transfer_queues_enabled"
            | "tree_quality"
            | "tree_tessellation_enabled"
            | "imposter_quality"
            | "vehicle_lod_bias"
            | "vehicle_max_texture_quality"
            | "vehicle_hd_count"
            | "volumetrics_lighting_quality"
            | "volumetrics_raymarch_resolution_unclamped"
            | "water_lighting_quality"
            | "water_reflection_res_x"
            | "water_reflection_res_y"
            | "water_reflection_ssr"
            | "water_simulation_quality"
            | "water_surface_wave_sim_quality"
            | "water_tessellation_quality"
            | "weapon_max_texture_quality"
            | "world_height_shadow_quality"
            | "map_msaa"
            | "vrs_enabled"
            | "timecycle_quality"
            | "manual_mip_bias"
    )
}

fn known_choices(key: &str) -> Vec<String> {
    let list: &[&str] = match key.to_ascii_lowercase().as_str() {
        "resolution" => &[
            "3840x2400",
            "3840x2160",
            "3440x1440",
            "2560x1600",
            "2560x1440",
            "1920x1200",
            "1920x1080",
            "1680x1050",
            "1664x936",
            "1280x800",
            "1280x720",
        ],
        "display_mode" => &["borderless", "windowed"],
        "frame_rate" => &["20", "30", "40", "60", "120"],
        "upscaler" => &["off", "dlss", "fsr", "xess"],
        "upscaler_mode" => &[
            "native",
            "ultra quality",
            "quality",
            "balanced",
            "performance",
            "ultra performance",
        ],
        "upscaler_sharpening" => &[
            "off", "0.1", "0.2", "0.3", "0.4", "0.5", "0.6", "0.7", "0.8", "0.9", "1",
        ],
        "upscaler_sharpener" => &["rcas", "cas", "nis"],
        "hdr_peak_brightness" => &[
            "400", "500", "600", "700", "800", "900", "1000", "1100", "1200", "1300",
            "1400", "1500", "1600", "1700", "1800", "1900", "2000", "2500", "3000", "4000",
        ],
        "hdr_black_level" | "hdr_brightness" => &[
            "0", "5", "10", "15", "20", "25", "30", "35", "40", "45", "50",
            "55", "60", "65", "70", "75", "80", "85", "90", "95", "100",
        ],
        "hdr_paper_white" => &["80", "100", "120", "150", "180", "203", "250", "300", "400", "500"],
        "frame_generation" => &["off", "2x", "3x", "4x"],
        "frame_generator" => &["dlss", "fsr", "xess"],
        "reflex" => &["off", "on", "boost"],
        "texture_detail" => &["full", "1 level down", "2 levels down"],
        "first_person_fov" => &[
            "70", "71", "72", "73", "74", "75", "76", "77", "78", "79",
            "80", "81", "82", "83", "84", "85", "86", "87", "88", "89",
            "90", "91", "92", "93", "94", "95", "96", "97", "98", "99",
            "100", "101", "102", "103", "104", "105", "106", "107", "108", "109",
            "110", "111", "112", "113", "114", "115", "116", "117", "118", "119", "120",
        ],
        "draw_scale" => &["20%", "30%", "40%", "50%", "60%", "70%", "80%", "90%", "100%", "125%", "150%"],
        "crowd_density" | "traffic_density" => &[
            "0%", "10%", "25%", "40%", "50%", "65%", "75%", "85%", "100%", "125%", "150%",
        ],
        "scaling_mode" => &[
            "1/1", "1/2", "2/3", "3/4", "4/5", "5/6", "7/8", "9/10", "11/12", "14/15", "29/30",
        ],
        "taa" => &["0", "1", "2"],
        "motion_blur_limit" => &["4", "8", "12", "16", "24", "32"],
        "motion_blur_scale" => &["0.25", "0.5", "0.75", "1", "1.5", "2"],
        "gamma" => &[
            "0", "1", "2", "3", "4", "5", "6", "7", "8", "9", "10", "11", "12", "13", "14", "15",
            "16", "17", "18", "19", "20", "21", "22", "23", "24", "25", "26", "27", "28", "29", "30",
        ],
        "sync_interval" => &["1", "2", "3", "4"],
        "panel_scale" => &["75%", "100%", "125%", "150%", "200%"],
        "perf_alerts" => &["auto", "always", "off"],
        "neural_rendering_scale" => &["100%", "75%", "50%", "25%"],
        "frame_warp_reach" => &["1.0", "1.5", "1.9", "2.5", "3.0", "4.0"],
        "left_stick_sensitivity" | "right_stick_sensitivity" => &[
            "25%", "50%", "60%", "70%", "80%", "90%", "100%", "110%", "120%", "130%", "140%", "150%", "175%", "200%",
        ],
        "left_stick_curve" | "right_stick_curve" => &["linear", "quadratic"],
        "hdr"
        | "ray_reconstruction"
        | "neural_rendering"
        | "frame_warp"
        | "rain_fix"
        | "motion_blur"
        | "depth_of_field"
        | "vignette"
        | "aim_vignette"
        | "dark_edges"
        | "heat_haze"
        | "first_person"
        | "async_compute_enabled"
        | "damage_models_enabled"
        | "rt_lod_light_shadows"
        | "rt_dynamic_shadows"
        | "shadow_alpha_tinted_shadows"
        | "shadow_long_shadows"
        | "shadow_particle_shadows"
        | "transfer_queues_enabled"
        | "tree_tessellation_enabled"
        | "volumetrics_raymarch_resolution_unclamped"
        | "water_reflection_ssr"
        | "map_msaa"
        | "vrs_enabled" => &["off", "on"],
        _ => &[],
    };

    list.iter().map(|s| (*s).to_string()).collect()
}
