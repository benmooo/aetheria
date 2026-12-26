//! `audio.inspect` and `ui.validate` command handlers on [`SessionManager`] (Horizon 4).

use std::collections::BTreeSet;
use std::path::Path;

use aetheria_audio::{
    AudioBusesSpec, AudioPlanner, DEFAULT_PRESENTATION_SEED, NullAudioBackend, PlanOutcome,
    parse_audio_table, validate_audio_table, validate_audio_table_with_manifest,
};
use aetheria_math::{Tick, canonicalize_f32};
use aetheria_sim::PresentationCue;
use aetheria_spec::{AssetManifest, Diagnostic, DiagnosticSeverity, toml_error_to_diagnostic};
use aetheria_ui::{
    LayoutOptions, LocaleTable, UiDataContext, UiDiagnosticSeverity, UiValidationConfig,
    parse_ui_screen_toml, solve_layout, validate_ui_screen,
};
use serde_json::Value;

use super::SessionManager;
use super::helpers::{load_optional_locale, resolve_optional_project_root};
use crate::commands::{
    AudioCueSummary, AudioInspectParams, AudioInspectResult, BgmTrackSummary, UiScreenDiagnostic,
    UiScreenValidationSummary, UiValidateParams, UiValidateResult,
};
use crate::error::{ErrorCode, ProtocolError};
use crate::sandbox::validate_scoped_path;

impl SessionManager {
    // -----------------------------------------------------------------------
    // Horizon 4: audio.inspect, ui.validate
    // -----------------------------------------------------------------------

    pub(super) fn audio_inspect(
        &self,
        p: AudioInspectParams,
    ) -> Result<AudioInspectResult, ProtocolError> {
        let canon_root = resolve_optional_project_root(p.project_path.as_deref())?;

        if let Some(ref rel) = p.table_path {
            let root = canon_root.as_deref().ok_or_else(|| {
                ProtocolError::path_escape(
                    "audio.inspect `table_path` requires a sandboxed disk project_path",
                )
            })?;
            let _ = validate_scoped_path(root, Path::new(rel))?;
        }

        let (file_label, table_src) = if let Some(inline) = p.table_toml {
            ("<inline>".to_string(), inline)
        } else {
            let root = canon_root.as_deref().ok_or_else(|| {
                ProtocolError::invalid_params(
                    "audio.inspect requires either a disk `project_path` or inline `table_toml`",
                )
            })?;
            let rel = p.table_path.as_deref().unwrap_or("tables/audio.toml");
            let resolved = validate_scoped_path(root, Path::new(rel))?;
            if !resolved.is_file() {
                return Ok(AudioInspectResult {
                    ok: false,
                    buses: AudioBusesSpec::default(),
                    cues: Vec::new(),
                    bgm: Vec::new(),
                    diagnostics: vec![Diagnostic::new(
                        rel,
                        1,
                        1,
                        "missing_audio_table",
                        DiagnosticSeverity::Error,
                        format!("Audio table file `{rel}` not found inside project root."),
                        "Create tables/audio.toml or pass inline `table_toml`.",
                    )],
                    dry_run_events: None,
                });
            }
            let src = std::fs::read_to_string(&resolved).map_err(|err| {
                ProtocolError::new(
                    ErrorCode::ErrInternal,
                    format!("Failed reading audio table `{rel}`: {err}"),
                )
            })?;
            (rel.to_string(), src)
        };

        let mut diagnostics = Vec::new();
        let manifest: Option<AssetManifest> = if let Some(ref man_src) = p.manifest_toml {
            match toml::from_str::<AssetManifest>(man_src) {
                Ok(m) => Some(m),
                Err(err) => {
                    diagnostics.push(toml_error_to_diagnostic(
                        "assets/manifest.toml",
                        man_src,
                        &err,
                        "manifest_toml_parse",
                    ));
                    None
                }
            }
        } else if let Some(ref root) = canon_root {
            let man_rel = "assets/manifest.toml";
            let man_path = validate_scoped_path(root, Path::new(man_rel))?;
            if man_path.is_file() {
                let man_src = std::fs::read_to_string(&man_path).map_err(|err| {
                    ProtocolError::new(
                        ErrorCode::ErrInternal,
                        format!("Failed reading `{man_rel}`: {err}"),
                    )
                })?;
                match toml::from_str::<AssetManifest>(&man_src) {
                    Ok(m) => Some(m),
                    Err(err) => {
                        diagnostics.push(toml_error_to_diagnostic(
                            man_rel,
                            &man_src,
                            &err,
                            "manifest_toml_parse",
                        ));
                        None
                    }
                }
            } else {
                None
            }
        } else {
            None
        };

        let table = match parse_audio_table(&file_label, &table_src) {
            Ok(t) => t,
            Err(parse_diags) => {
                diagnostics.extend(parse_diags);
                diagnostics.sort_by(|a, b| a.sort_key().cmp(&b.sort_key()));
                return Ok(AudioInspectResult {
                    ok: false,
                    buses: AudioBusesSpec::default(),
                    cues: Vec::new(),
                    bgm: Vec::new(),
                    diagnostics,
                    dry_run_events: None,
                });
            }
        };

        let val_diags = match manifest.as_ref() {
            Some(m) => validate_audio_table_with_manifest(&file_label, &table_src, &table, m),
            None => validate_audio_table(&file_label, &table_src, &table),
        };
        diagnostics.extend(val_diags);

        let dry_run_events = if p.dry_run {
            let seed = p.dry_run_seed.unwrap_or(DEFAULT_PRESENTATION_SEED);
            let [lx, ly] = p.listener.unwrap_or([0.0, 0.0]);
            let mut planner = AudioPlanner::new(table.clone(), seed);
            let mut backend = NullAudioBackend::new();
            let trigger_bgm = p.dry_run_cues.is_none();
            let cue_ids: Vec<String> = p
                .dry_run_cues
                .unwrap_or_else(|| table.cue.keys().cloned().collect());
            let mut now_ms: u64 = 0;
            for cue_id in &cue_ids {
                let cue = PresentationCue::new(Tick::ZERO, cue_id.clone(), None, lx, ly, 1.0);
                let outcome = planner.plan_cue(&cue, lx, ly, now_ms);
                match outcome {
                    PlanOutcome::Play(req) => {
                        let _ = aetheria_audio::AudioBackend::play_sfx(&mut backend, &req);
                    }
                    PlanOutcome::Drop { cue_id, reason } => {
                        diagnostics.push(Diagnostic::new(
                            &file_label,
                            1,
                            1,
                            "audio_dry_run_dropped",
                            DiagnosticSeverity::Warn,
                            format!(
                                "Dry-run cue `{cue_id}` was dropped by planner ({reason:?})."
                            ),
                            "Check cue declaration, min_interval_ms, max_voices, gain, and spatial_falloff_radius.",
                        ));
                    }
                }
                now_ms = now_ms.saturating_add(16);
            }
            if trigger_bgm {
                for track_id in table.bgm.keys() {
                    let _ = planner.trigger_bgm(&mut backend, track_id);
                }
            }
            Some(backend.events().to_vec())
        } else {
            None
        };

        diagnostics.sort_by(|a, b| a.sort_key().cmp(&b.sort_key()));
        let ok = !diagnostics.iter().any(|d| d.severity.is_blocking());

        let cues = table
            .cue
            .into_iter()
            .map(|(id, c)| AudioCueSummary {
                id,
                asset: c.asset,
                bus: c.bus,
                gain: c.gain,
                pitch_jitter: c.pitch_jitter,
                min_interval_ms: c.min_interval_ms,
                max_voices: c.max_voices,
                spatial_falloff_radius: c.spatial_falloff_radius,
            })
            .collect();
        let bgm = table
            .bgm
            .into_iter()
            .map(|(id, b)| BgmTrackSummary {
                id,
                asset: b.asset,
                bus: b.bus,
                gain: b.gain,
                looping: b.looping,
                crossfade_ms: b.crossfade_ms,
            })
            .collect();

        Ok(AudioInspectResult {
            ok,
            buses: table.buses,
            cues,
            bgm,
            diagnostics,
            dry_run_events,
        })
    }

    pub(super) fn ui_validate(
        &self,
        p: UiValidateParams,
    ) -> Result<UiValidateResult, ProtocolError> {
        let canon_root = resolve_optional_project_root(p.project_path.as_deref())?;

        // Enforce path sandbox checks upfront on every caller-supplied relative path.
        for (field, maybe_rel) in [
            ("screen_path", p.screen_path.as_deref()),
            ("ui_dir", p.ui_dir.as_deref()),
            ("locale_path", p.locale_path.as_deref()),
        ] {
            if let Some(rel) = maybe_rel {
                let root = canon_root.as_deref().ok_or_else(|| {
                    ProtocolError::path_escape(format!(
                        "ui.validate `{field}` requires a sandboxed disk project_path"
                    ))
                })?;
                let _ = validate_scoped_path(root, Path::new(rel))?;
            }
        }

        let data_ctx = if let Some(ref raw_ctx) = p.context_json {
            let val: Value = serde_json::from_str(raw_ctx).map_err(|err| {
                ProtocolError::invalid_params(format!("Invalid `context_json`: {err}"))
            })?;
            Some(UiDataContext::from_json(val))
        } else {
            None
        };

        let mut global_diagnostics: Vec<UiScreenDiagnostic> = Vec::new();
        let primary_locale = load_optional_locale(
            canon_root.as_deref(),
            p.locale_toml.as_deref(),
            p.locale_path.as_deref(),
            "i18n/en.toml",
            &mut global_diagnostics,
        )?;
        let fallback_locale = if let Some(ref fb_src) = p.fallback_locale_toml {
            match LocaleTable::from_toml_str(fb_src) {
                Ok(t) => Some(t),
                Err(err) => {
                    global_diagnostics.push(UiScreenDiagnostic {
                        file: "<fallback_locale>".to_string(),
                        screen_id: None,
                        severity: UiDiagnosticSeverity::Error,
                        code: "locale_parse".to_string(),
                        widget_id: None,
                        message: err.to_string(),
                    });
                    None
                }
            }
        } else {
            None
        };

        let default_cfg = UiValidationConfig::default();
        let cfg = UiValidationConfig {
            viewport_w: p.viewport_w.unwrap_or(default_cfg.viewport_w),
            viewport_h: p.viewport_h.unwrap_or(default_cfg.viewport_h),
            center_zone_pct: p.center_zone_pct.unwrap_or(default_cfg.center_zone_pct),
            max_center_occlusion_pct: p
                .max_center_occlusion_pct
                .unwrap_or(default_cfg.max_center_occlusion_pct),
        };

        let screen_sources: Vec<(String, String)> = if let Some(inline) = p.screen_toml {
            vec![("<inline>".to_string(), inline)]
        } else {
            let root = canon_root.as_deref().ok_or_else(|| {
                ProtocolError::invalid_params(
                    "ui.validate requires either a disk `project_path` or inline `screen_toml`",
                )
            })?;
            if let Some(ref rel) = p.screen_path {
                let resolved = validate_scoped_path(root, Path::new(rel))?;
                if !resolved.is_file() {
                    global_diagnostics.push(UiScreenDiagnostic {
                        file: rel.clone(),
                        screen_id: None,
                        severity: UiDiagnosticSeverity::Error,
                        code: "missing_ui_screen".to_string(),
                        widget_id: None,
                        message: format!("UI screen file `{rel}` not found inside project root."),
                    });
                    return Ok(UiValidateResult {
                        ok: false,
                        screens: Vec::new(),
                        center_occlusion_pct: 0.0,
                        diagnostics: global_diagnostics,
                    });
                }
                let src = std::fs::read_to_string(&resolved).map_err(|err| {
                    ProtocolError::new(
                        ErrorCode::ErrInternal,
                        format!("Failed reading UI screen `{rel}`: {err}"),
                    )
                })?;
                vec![(rel.clone(), src)]
            } else {
                let ui_rel = p.ui_dir.as_deref().unwrap_or("ui");
                let ui_dir_path = validate_scoped_path(root, Path::new(ui_rel))?;
                if !ui_dir_path.is_dir() {
                    global_diagnostics.push(UiScreenDiagnostic {
                        file: ui_rel.to_string(),
                        screen_id: None,
                        severity: UiDiagnosticSeverity::Error,
                        code: "missing_ui_dir".to_string(),
                        widget_id: None,
                        message: format!("UI directory `{ui_rel}` not found inside project root."),
                    });
                    return Ok(UiValidateResult {
                        ok: false,
                        screens: Vec::new(),
                        center_occlusion_pct: 0.0,
                        diagnostics: global_diagnostics,
                    });
                }
                let mut discovered = Vec::new();
                let entries = std::fs::read_dir(&ui_dir_path).map_err(|err| {
                    ProtocolError::new(
                        ErrorCode::ErrInternal,
                        format!("Failed reading UI directory `{ui_rel}`: {err}"),
                    )
                })?;
                for entry in entries {
                    let entry = entry.map_err(|err| {
                        ProtocolError::new(
                            ErrorCode::ErrInternal,
                            format!("Failed iterating UI directory `{ui_rel}`: {err}"),
                        )
                    })?;
                    let fname = entry.file_name();
                    let Some(fname_str) = fname.to_str() else {
                        continue;
                    };
                    if !fname_str.ends_with(".toml") {
                        continue;
                    }
                    let rel_file = format!("{ui_rel}/{fname_str}");
                    let resolved = validate_scoped_path(root, Path::new(&rel_file))?;
                    if resolved.is_file() {
                        discovered.push((rel_file, resolved));
                    }
                }
                discovered.sort_by(|a, b| a.0.cmp(&b.0));
                let mut out = Vec::with_capacity(discovered.len());
                for (rel_file, resolved) in discovered {
                    let src = std::fs::read_to_string(&resolved).map_err(|err| {
                        ProtocolError::new(
                            ErrorCode::ErrInternal,
                            format!("Failed reading UI screen `{rel_file}`: {err}"),
                        )
                    })?;
                    out.push((rel_file, src));
                }
                out
            }
        };

        let mut screens = Vec::with_capacity(screen_sources.len());
        let mut all_diagnostics = global_diagnostics;
        let mut max_occlusion: f32 = 0.0;

        for (file, src) in screen_sources {
            let spec = match parse_ui_screen_toml(&src) {
                Ok(s) => s,
                Err(err) => {
                    all_diagnostics.push(UiScreenDiagnostic {
                        file,
                        screen_id: None,
                        severity: UiDiagnosticSeverity::Error,
                        code: "toml_parse".to_string(),
                        widget_id: None,
                        message: err.to_string(),
                    });
                    continue;
                }
            };

            let report = validate_ui_screen(
                &spec,
                primary_locale.as_ref(),
                fallback_locale.as_ref(),
                cfg,
            );
            let mut screen_diags: Vec<UiScreenDiagnostic> = report
                .diagnostics
                .iter()
                .map(|d| {
                    let code_str = serde_json::to_value(d.code)
                        .ok()
                        .and_then(|v| v.as_str().map(ToOwned::to_owned))
                        .unwrap_or_else(|| "unknown".to_string());
                    UiScreenDiagnostic {
                        file: file.clone(),
                        screen_id: Some(report.screen_id.clone()),
                        severity: d.severity,
                        code: code_str,
                        widget_id: d.widget_id.clone(),
                        message: d.message.clone(),
                    }
                })
                .collect();

            let mut clipped_set: BTreeSet<String> =
                report.clipped_text_widgets.into_iter().collect();
            let draw_command_count = if let Some(ref ctx) = data_ctx {
                let ctx_layout = solve_layout(
                    &spec,
                    cfg.viewport_w,
                    cfg.viewport_h,
                    LayoutOptions {
                        locale: primary_locale.as_ref(),
                        fallback_locale: fallback_locale.as_ref(),
                        data: Some(ctx),
                        focused_widget: None,
                        focused_slot: None,
                    },
                );
                for wl in ctx_layout.widgets.values() {
                    if wl.visible && wl.text_clipped && clipped_set.insert(wl.id.clone()) {
                        screen_diags.push(UiScreenDiagnostic {
                            file: file.clone(),
                            screen_id: Some(report.screen_id.clone()),
                            severity: UiDiagnosticSeverity::Warning,
                            code: "clipped_text".to_string(),
                            widget_id: Some(wl.id.clone()),
                            message: format!(
                                "widget `{}` text ({}x{}px) clips inside {}x{}px bounds with context_json",
                                wl.id,
                                wl.measured_text_px.0,
                                wl.measured_text_px.1,
                                wl.rect.w,
                                wl.rect.h
                            ),
                        });
                    }
                }
                ctx_layout.commands.len()
            } else {
                report.layout.commands.len()
            };

            if report.center_occlusion_pct > max_occlusion {
                max_occlusion = report.center_occlusion_pct;
            }
            all_diagnostics.extend(screen_diags.iter().cloned());
            screens.push(UiScreenValidationSummary {
                file,
                screen_id: report.screen_id,
                ok: report.ok,
                center_occlusion_pct: canonicalize_f32(report.center_occlusion_pct),
                missing_i18n_keys: report.missing_i18n_keys,
                out_of_bounds_widgets: report.out_of_bounds_widgets,
                clipped_text_widgets: clipped_set.into_iter().collect(),
                overlapping_button_pairs: report.overlapping_button_pairs,
                draw_command_count,
                diagnostics: screen_diags,
            });
        }

        all_diagnostics.sort_by(|a, b| {
            (&a.file, &a.code, &a.widget_id, &a.message).cmp(&(
                &b.file,
                &b.code,
                &b.widget_id,
                &b.message,
            ))
        });

        let ok = !all_diagnostics
            .iter()
            .any(|d| d.severity == UiDiagnosticSeverity::Error);

        Ok(UiValidateResult {
            ok,
            screens,
            center_occlusion_pct: canonicalize_f32(max_occlusion),
            diagnostics: all_diagnostics,
        })
    }
}
