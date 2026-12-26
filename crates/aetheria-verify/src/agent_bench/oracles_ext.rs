use std::collections::{BTreeMap, BTreeSet};

use aetheria_spec::ALLOWED_SCRIPT_CAPABILITIES;
use serde_json::Value;

use crate::feel::{parse_hex_rgb, wcag_contrast_ratio};
use crate::reachability::{
    PlatformerReachConfig, solve_level_reachability, solve_platformer_reachability,
};

use super::oracles::{compile_toml_subset, hash_diags_and_state, primary_level_id};
use super::types::TaskManifest;

pub(super) fn evaluate_oracle_ext(
    manifest: &TaskManifest,
    files: &BTreeMap<String, String>,
    diags: &mut Vec<String>,
    extra: &mut String,
) -> Result<bool, (bool, Vec<String>, String)> {
    let passed = match manifest.oracle_id.as_str() {
        "level_two_key_dungeon" => match compile_toml_subset(files) {
            Ok(proj) => {
                extra.push_str(&proj.spec_hash.to_hex());
                let Some(level) = primary_level_id(&proj).and_then(|id| proj.levels.get(&id))
                else {
                    diags.push("fail: no level found".to_string());
                    return Err((
                        false,
                        diags.clone(),
                        hash_diags_and_state(false, diags, extra),
                    ));
                };
                let mut keys = BTreeSet::new();
                let mut locked_doors = BTreeSet::new();
                for t in &level.tiles {
                    if let Some(k) = t.strip_prefix("spawn:key_") {
                        keys.insert(k.to_string());
                    }
                    if let Some(d) = t.strip_prefix("door_locked:") {
                        locked_doors.insert(d.to_string());
                    }
                }
                match solve_level_reachability(level, 12.0) {
                    Ok(rep) => {
                        let ok = keys.len() >= 2
                            && locked_doors.len() >= 2
                            && rep.reachable
                            && rep.softlocks.is_empty()
                            && rep.clearance_issues.is_empty();
                        if ok {
                            diags.push(format!(
                                "ok: 2-key dungeon reachable (keys={keys:?}, doors={locked_doors:?}, path={})",
                                rep.solution_path.len()
                            ));
                        } else {
                            diags.push(format!(
                                "fail: keys={keys:?} doors={locked_doors:?} reachable={} softlocks={:?} clearance={:?}",
                                rep.reachable, rep.softlocks, rep.clearance_issues
                            ));
                        }
                        ok
                    }
                    Err(e) => {
                        diags.push(format!("fail: reachability error: {e}"));
                        false
                    }
                }
            }
            Err(errs) => {
                diags.extend(errs);
                false
            }
        },

        "level_platformer_secret_shard" => match compile_toml_subset(files) {
            Ok(proj) => {
                extra.push_str(&proj.spec_hash.to_hex());
                let Some(level) = primary_level_id(&proj).and_then(|id| proj.levels.get(&id))
                else {
                    diags.push("fail: no level found".to_string());
                    return Err((
                        false,
                        diags.clone(),
                        hash_diags_and_state(false, diags, extra),
                    ));
                };
                let has_shard = level.tiles.iter().any(|t| t.starts_with("shard:"));
                let strict_cfg = PlatformerReachConfig {
                    require_all_shards: true,
                    allow_wall_jump: true,
                    max_jump_height_tiles: 3.5,
                    max_jump_distance_tiles: 5.5,
                    ..Default::default()
                };
                let opt_cfg = PlatformerReachConfig {
                    require_all_shards: false,
                    ..strict_cfg.clone()
                };
                match (
                    solve_platformer_reachability(level, &strict_cfg),
                    solve_platformer_reachability(level, &opt_cfg),
                ) {
                    (Ok(strict), Ok(opt)) => {
                        let ok = has_shard
                            && strict.reachable
                            && opt.reachable
                            && strict.softlocks.is_empty()
                            && strict.unreached_targets.is_empty();
                        if ok {
                            diags.push(format!(
                                "ok: platformer stage `{}` with secret shard reachable (edges={})",
                                level.id,
                                strict.solution_edges.len()
                            ));
                        } else {
                            diags.push(format!(
                                "fail: has_shard={has_shard} strict_reachable={} unreached={:?} softlocks={:?}",
                                strict.reachable, strict.unreached_targets, strict.softlocks
                            ));
                        }
                        ok
                    }
                    (Err(e), _) | (_, Err(e)) => {
                        diags.push(format!("fail: platformer solver error: {e}"));
                        false
                    }
                }
            }
            Err(errs) => {
                diags.extend(errs);
                false
            }
        },

        "level_widen_choke_corridor" => match compile_toml_subset(files) {
            Ok(proj) => {
                extra.push_str(&proj.spec_hash.to_hex());
                let Some(level) = primary_level_id(&proj).and_then(|id| proj.levels.get(&id))
                else {
                    diags.push("fail: no level found".to_string());
                    return Err((
                        false,
                        diags.clone(),
                        hash_diags_and_state(false, diags, extra),
                    ));
                };
                let player_diam = manifest
                    .oracle_params
                    .get("player_diameter")
                    .and_then(Value::as_f64)
                    .unwrap_or(14.0) as f32;
                match solve_level_reachability(level, player_diam) {
                    Ok(rep) => {
                        let ok = rep.reachable
                            && rep.softlocks.is_empty()
                            && rep.clearance_issues.is_empty();
                        if ok {
                            diags.push(format!(
                                "ok: corridor widened; 0 clearance issues at diameter {player_diam}"
                            ));
                        } else {
                            diags.push(format!(
                                "fail: reachable={} clearance_issues={}",
                                rep.reachable,
                                rep.clearance_issues.len()
                            ));
                        }
                        ok
                    }
                    Err(e) => {
                        diags.push(format!("fail: reachability error: {e}"));
                        false
                    }
                }
            }
            Err(errs) => {
                diags.extend(errs);
                false
            }
        },

        "feature_enemy_telegraph_audio" => match compile_toml_subset(files) {
            Ok(proj) => {
                extra.push_str(&proj.spec_hash.to_hex());
                let min_telegraph = manifest
                    .oracle_params
                    .get("min_telegraph_ticks")
                    .and_then(Value::as_u64)
                    .unwrap_or(12) as u32;
                let mut ok = true;
                for (id, e) in &proj.enemies {
                    if e.telegraph_ticks < min_telegraph {
                        ok = false;
                        diags.push(format!(
                            "fail: enemy `{id}` telegraph_ticks={} < {min_telegraph}",
                            e.telegraph_ticks
                        ));
                    }
                }
                let audio_src = files
                    .get("tables/audio.toml")
                    .map(String::as_str)
                    .unwrap_or("");
                let manifest_src = files
                    .get("assets/manifest.toml")
                    .map(String::as_str)
                    .unwrap_or("");
                let has_telegraph_cue = audio_src.contains("[cue.sfx_enemy_telegraph]");
                let has_asset_ref = audio_src.contains("audio_enemy_telegraph")
                    && manifest_src.contains("id = \"audio_enemy_telegraph\"");
                if !has_telegraph_cue {
                    ok = false;
                    diags.push(
                        "fail: missing `[cue.sfx_enemy_telegraph]` in tables/audio.toml"
                            .to_string(),
                    );
                }
                if !has_asset_ref {
                    ok = false;
                    diags.push("fail: missing `audio_enemy_telegraph` link between tables/audio.toml and assets/manifest.toml".to_string());
                }
                if ok {
                    diags.push(
                        "ok: enemy telegraph ticks and audio cue/manifest entry verified"
                            .to_string(),
                    );
                }
                ok
            }
            Err(errs) => {
                diags.extend(errs);
                false
            }
        },

        "feature_declarative_pause_hud" => {
            let mut ok = true;
            let pause_src = files.get("ui/pause.toml").map(String::as_str).unwrap_or("");
            if pause_src.is_empty() {
                ok = false;
                diags.push("fail: missing ui/pause.toml".to_string());
            } else {
                for req in [
                    "blocks_gameplay_input = true",
                    "[[widget]]",
                    "resume",
                    "text_key",
                    "fg_hex",
                    "bg_hex",
                ] {
                    if !pause_src.contains(req) {
                        ok = false;
                        diags.push(format!("fail: ui/pause.toml missing `{req}`"));
                    }
                }
                // Check WCAG contrast for every fg_hex/bg_hex pair defined in pause.toml.
                let mut fg: Option<(u8, u8, u8)> = None;
                let mut bg: Option<(u8, u8, u8)> = None;
                for line in pause_src.lines() {
                    let t = line.trim();
                    if let Some((k, v)) = t.split_once('=') {
                        let k = k.trim();
                        let v = v.trim().trim_matches('"');
                        if k == "fg_hex" {
                            fg = parse_hex_rgb(v);
                        } else if k == "bg_hex" {
                            bg = parse_hex_rgb(v);
                        }
                    }
                    if let (Some(f), Some(b)) = (fg, bg) {
                        let ratio = wcag_contrast_ratio(f, b);
                        if ratio < 4.5 {
                            ok = false;
                            diags.push(format!("fail: pause widget contrast {ratio:.2} < 4.5"));
                        }
                        fg = None;
                        bg = None;
                    }
                }
            }
            let en_keys =
                collect_toml_i18n_keys(files.get("i18n/en.toml").map(String::as_str).unwrap_or(""));
            let zh_keys = collect_toml_i18n_keys(
                files
                    .get("i18n/zh-CN.toml")
                    .map(String::as_str)
                    .unwrap_or(""),
            );
            for key in ["pause.title", "pause.resume"] {
                if !en_keys.contains(key) {
                    ok = false;
                    diags.push(format!("fail: i18n/en.toml missing `{key}`"));
                }
                if !zh_keys.contains(key) {
                    ok = false;
                    diags.push(format!("fail: i18n/zh-CN.toml missing `{key}`"));
                }
            }
            if ok {
                diags.push(
                    "ok: ui/pause.toml valid, blocking input, i18n parity & WCAG >= 4.5"
                        .to_string(),
                );
            }
            ok
        }

        "feature_wit_on_tick_status" => match compile_toml_subset(files) {
            Ok(proj) => {
                extra.push_str(&proj.spec_hash.to_hex());
                let mut ok = true;
                let script_entry = proj.manifest.scripts.get("status_regen");
                match script_entry {
                    Some(entry) => {
                        for cap in &entry.capabilities {
                            if !ALLOWED_SCRIPT_CAPABILITIES.contains(&cap.as_str()) {
                                ok = false;
                                diags.push(format!("fail: disallowed script capability `{cap}`"));
                            }
                        }
                    }
                    None => {
                        ok = false;
                        diags.push(
                            "fail: missing `[scripts.status_regen]` entry in game.toml".to_string(),
                        );
                    }
                }
                match files.get("scripts/status_regen.wat") {
                    Some(wat) => {
                        if !wat_parens_balanced(wat) {
                            ok = false;
                            diags.push(
                                "fail: scripts/status_regen.wat has unbalanced parentheses"
                                    .to_string(),
                            );
                        }
                        if !wat.contains("(export \"on_tick\")") {
                            ok = false;
                            diags.push(
                                "fail: scripts/status_regen.wat missing `on_tick` export"
                                    .to_string(),
                            );
                        }
                        if !wat.contains("\"aetheria_host\"") {
                            ok = false;
                            diags.push(
                                "fail: scripts/status_regen.wat missing `aetheria_host` import ABI"
                                    .to_string(),
                            );
                        }
                        if wat.contains("wasi_snapshot_preview1") || wat.contains("fd_write") {
                            ok = false;
                            diags.push("fail: scripts/status_regen.wat references forbidden WASI ambient import".to_string());
                        }
                    }
                    None => {
                        ok = false;
                        diags.push("fail: missing scripts/status_regen.wat".to_string());
                    }
                }
                if ok {
                    diags.push(
                        "ok: WIT/WAT status_regen on_tick script and capabilities verified"
                            .to_string(),
                    );
                }
                ok
            }
            Err(errs) => {
                diags.extend(errs);
                false
            }
        },

        other => {
            diags.push(format!("fail: unknown oracle_id `{other}`"));
            false
        }
    };

    Ok(passed)
}

fn collect_toml_i18n_keys(src: &str) -> BTreeSet<String> {
    let mut keys = BTreeSet::new();
    let mut section = String::new();
    for line in src.lines() {
        let trimmed = line.split('#').next().unwrap_or("").trim();
        if trimmed.is_empty() {
            continue;
        }
        if trimmed.starts_with('[') && trimmed.ends_with(']') {
            section = trimmed[1..trimmed.len() - 1].trim().to_string();
            continue;
        }
        if let Some((raw_key, _)) = trimmed.split_once('=') {
            let k = raw_key.trim().trim_matches('"');
            if section.is_empty() {
                keys.insert(k.to_string());
            } else {
                keys.insert(format!("{section}.{k}"));
            }
        }
    }
    keys
}

fn wat_parens_balanced(src: &str) -> bool {
    let mut depth = 0i64;
    let mut in_string = false;
    let mut escaped = false;
    for line in src.lines() {
        let mut chars = line.chars().peekable();
        while let Some(ch) = chars.next() {
            if in_string {
                if escaped {
                    escaped = false;
                } else if ch == '\\' {
                    escaped = true;
                } else if ch == '"' {
                    in_string = false;
                }
                continue;
            }
            if ch == ';' && chars.peek() == Some(&';') {
                break;
            }
            match ch {
                '"' => in_string = true,
                '(' => depth += 1,
                ')' => {
                    depth -= 1;
                    if depth < 0 {
                        return false;
                    }
                }
                _ => {}
            }
        }
    }
    depth == 0 && !in_string
}
