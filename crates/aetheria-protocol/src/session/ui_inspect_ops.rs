//! `ui.inspect` command handler: layout inspection plus stateful interactive widget snapshots.

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

use aetheria_ui::{
    LayoutOptions, LocaleTable, Slider, SliderOrientation, UiDataContext, UiDiagnosticSeverity,
    UiDrawShape, UiValidationConfig, UiWidgetKind, parse_ui_screen_toml, solve_layout,
    validate_ui_screen,
};
use serde_json::Value;

use super::SessionManager;
use super::helpers::{load_optional_locale, resolve_optional_project_root};
use super::ui_inspect_widgets::build_explicit_widget;
use crate::commands::{
    UiInspectParams, UiInspectResult, UiInspectSliderState, UiInspectViewport,
    UiInspectWidgetBounds, UiInspectWidgetState, UiInteractiveWidgetKind, UiScreenDiagnostic,
};
use crate::error::{ErrorCode, ProtocolError};
use crate::sandbox::validate_scoped_path;

const DEFAULT_INSPECT_SCREEN_TOML: &str = "[screen]\nid = \"inspect_default\"\n";

impl SessionManager {
    pub(super) fn ui_inspect(&self, p: UiInspectParams) -> Result<UiInspectResult, ProtocolError> {
        let canon_root = resolve_optional_project_root(p.project_path.as_deref())?;

        for (field, maybe_rel) in [
            ("screen_path", p.screen_path.as_deref()),
            ("ui_dir", p.ui_dir.as_deref()),
            ("locale_path", p.locale_path.as_deref()),
        ] {
            if let Some(rel) = maybe_rel {
                let root = canon_root.as_deref().ok_or_else(|| {
                    ProtocolError::path_escape(format!(
                        "ui.inspect `{field}` requires a sandboxed disk project_path"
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

        let default_cfg = UiValidationConfig::default();
        let cfg = UiValidationConfig {
            viewport_w: p.viewport_w.unwrap_or(default_cfg.viewport_w),
            viewport_h: p.viewport_h.unwrap_or(default_cfg.viewport_h),
            center_zone_pct: p.center_zone_pct.unwrap_or(default_cfg.center_zone_pct),
            max_center_occlusion_pct: p
                .max_center_occlusion_pct
                .unwrap_or(default_cfg.max_center_occlusion_pct),
        };
        let viewport = UiInspectViewport {
            width: cfg.viewport_w,
            height: cfg.viewport_h,
        };

        let mut diagnostics: Vec<UiScreenDiagnostic> = Vec::new();
        let primary_locale = load_optional_locale(
            canon_root.as_deref(),
            p.locale_toml.as_deref(),
            p.locale_path.as_deref(),
            "i18n/en.toml",
            &mut diagnostics,
        )?;
        let fallback_locale =
            parse_fallback_locale(p.fallback_locale_toml.as_deref(), &mut diagnostics);

        let (screen_file, screen_src) =
            match resolve_inspect_screen(canon_root.as_deref(), &p, &mut diagnostics)? {
                Some(src) => src,
                None => {
                    sort_diagnostics(&mut diagnostics);
                    return Ok(early_error_result(viewport, diagnostics));
                }
            };

        let spec = match parse_ui_screen_toml(&screen_src) {
            Ok(s) => s,
            Err(err) => {
                diagnostics.push(UiScreenDiagnostic {
                    file: screen_file,
                    screen_id: None,
                    severity: UiDiagnosticSeverity::Error,
                    code: "toml_parse".to_string(),
                    widget_id: None,
                    message: err.to_string(),
                });
                sort_diagnostics(&mut diagnostics);
                return Ok(early_error_result(viewport, diagnostics));
            }
        };

        let report = validate_ui_screen(
            &spec,
            primary_locale.as_ref(),
            fallback_locale.as_ref(),
            cfg,
        );
        for d in &report.diagnostics {
            let code = serde_json::to_value(d.code)
                .ok()
                .and_then(|v| v.as_str().map(ToOwned::to_owned))
                .unwrap_or_else(|| "unknown".to_string());
            diagnostics.push(UiScreenDiagnostic {
                file: screen_file.clone(),
                screen_id: Some(report.screen_id.clone()),
                severity: d.severity,
                code,
                widget_id: d.widget_id.clone(),
                message: d.message.clone(),
            });
        }

        let layout = solve_layout(
            &spec,
            cfg.viewport_w,
            cfg.viewport_h,
            LayoutOptions {
                locale: primary_locale.as_ref(),
                fallback_locale: fallback_locale.as_ref(),
                data: data_ctx.as_ref(),
                focused_widget: p.focused_widget.as_deref(),
                focused_slot: p.focused_slot,
            },
        );

        let widget_bounds: Vec<UiInspectWidgetBounds> = layout
            .widgets
            .values()
            .map(|wl| UiInspectWidgetBounds {
                id: wl.id.clone(),
                kind: wl.kind,
                rect: wl.rect,
                visible: wl.visible,
                focusable: wl.focusable,
                text: wl.resolved_text.clone(),
                text_clipped: wl.text_clipped,
            })
            .collect();
        let draw_command_count = layout.commands.len();

        let mut bar_ratio_bp: BTreeMap<&str, u16> = BTreeMap::new();
        for cmd in &layout.commands {
            if let UiDrawShape::Bar { ratio_bp, .. } = &cmd.shape {
                bar_ratio_bp
                    .entry(cmd.widget_id.as_str())
                    .or_insert(*ratio_bp);
            }
        }

        let mut explicit_ids: BTreeSet<String> = BTreeSet::new();
        for spec in &p.widgets {
            if spec.id.trim().is_empty() {
                return Err(ProtocolError::invalid_params(
                    "ui.inspect widget spec requires a non-empty `id`",
                ));
            }
            if !explicit_ids.insert(spec.id.clone()) {
                return Err(ProtocolError::invalid_params(format!(
                    "ui.inspect duplicate interactive widget id `{}`",
                    spec.id
                )));
            }
        }

        let mut interactive_widgets: Vec<UiInspectWidgetState> = Vec::new();
        for (id, wl) in &layout.widgets {
            if wl.kind != UiWidgetKind::Bar || explicit_ids.contains(id) {
                continue;
            }
            let ratio_bp = bar_ratio_bp.get(id.as_str()).copied().unwrap_or(0);
            let value = f32::from(ratio_bp) / 100.0;
            let state = Slider::with_state(
                0.0,
                100.0,
                value,
                1.0,
                SliderOrientation::Horizontal,
                false,
                false,
            );
            let ratio = state.ratio();
            let percent = state.percent();
            interactive_widgets.push(UiInspectWidgetState {
                id: id.clone(),
                kind: UiInteractiveWidgetKind::Slider,
                derived_from_layout: true,
                scroll_view: None,
                text_input: None,
                slider: Some(UiInspectSliderState {
                    state,
                    ratio,
                    percent,
                    bounds: Some(wl.rect),
                }),
                scroll_view_events: Vec::new(),
                text_input_events: Vec::new(),
                slider_events: Vec::new(),
            });
        }

        for widget in &p.widgets {
            let (kind, scroll_view, text_input, slider, sv_ev, ti_ev, sl_ev) =
                build_explicit_widget(widget, &layout.widgets)?;
            interactive_widgets.push(UiInspectWidgetState {
                id: widget.id.clone(),
                kind,
                derived_from_layout: false,
                scroll_view,
                text_input,
                slider,
                scroll_view_events: sv_ev,
                text_input_events: ti_ev,
                slider_events: sl_ev,
            });
        }

        sort_diagnostics(&mut diagnostics);
        let ok = !diagnostics
            .iter()
            .any(|d| d.severity == UiDiagnosticSeverity::Error);

        Ok(UiInspectResult {
            ok,
            screen_id: Some(spec.screen.id),
            viewport,
            widget_bounds,
            draw_command_count,
            interactive_widgets,
            diagnostics,
        })
    }
}

fn parse_fallback_locale(
    inline: Option<&str>,
    diagnostics: &mut Vec<UiScreenDiagnostic>,
) -> Option<LocaleTable> {
    let src = inline?;
    match LocaleTable::from_toml_str(src) {
        Ok(t) => Some(t),
        Err(err) => {
            diagnostics.push(UiScreenDiagnostic {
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
}

fn resolve_inspect_screen(
    canon_root: Option<&Path>,
    p: &UiInspectParams,
    diagnostics: &mut Vec<UiScreenDiagnostic>,
) -> Result<Option<(String, String)>, ProtocolError> {
    if let Some(ref inline) = p.screen_toml {
        return Ok(Some(("<inline>".to_string(), inline.clone())));
    }
    let Some(root) = canon_root else {
        return Ok(Some((
            "<default>".to_string(),
            DEFAULT_INSPECT_SCREEN_TOML.to_string(),
        )));
    };

    let rel = if let Some(ref rel) = p.screen_path {
        rel.clone()
    } else {
        let ui_rel = p.ui_dir.as_deref().unwrap_or("ui");
        let ui_dir_path = validate_scoped_path(root, Path::new(ui_rel))?;
        if !ui_dir_path.is_dir() {
            diagnostics.push(error_diag(
                ui_rel,
                "missing_ui_dir",
                format!("UI directory `{ui_rel}` not found inside project root."),
            ));
            return Ok(None);
        }
        let entries = std::fs::read_dir(&ui_dir_path).map_err(|err| {
            ProtocolError::new(
                ErrorCode::ErrInternal,
                format!("Failed reading UI directory `{ui_rel}`: {err}"),
            )
        })?;
        let mut files = Vec::new();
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
            if fname_str.ends_with(".toml") {
                files.push(format!("{ui_rel}/{fname_str}"));
            }
        }
        files.sort();
        let Some(first) = files.into_iter().next() else {
            diagnostics.push(error_diag(
                ui_rel,
                "missing_ui_screen",
                format!("No `*.toml` UI screen files found inside UI directory `{ui_rel}`."),
            ));
            return Ok(None);
        };
        first
    };

    let resolved = validate_scoped_path(root, Path::new(&rel))?;
    if !resolved.is_file() {
        diagnostics.push(error_diag(
            rel.clone(),
            "missing_ui_screen",
            format!("UI screen file `{rel}` not found inside project root."),
        ));
        return Ok(None);
    }
    let src = std::fs::read_to_string(&resolved).map_err(|err| {
        ProtocolError::new(
            ErrorCode::ErrInternal,
            format!("Failed reading UI screen `{rel}`: {err}"),
        )
    })?;
    Ok(Some((rel, src)))
}

fn error_diag(
    file: impl Into<String>,
    code: &str,
    message: impl Into<String>,
) -> UiScreenDiagnostic {
    UiScreenDiagnostic {
        file: file.into(),
        screen_id: None,
        severity: UiDiagnosticSeverity::Error,
        code: code.to_string(),
        widget_id: None,
        message: message.into(),
    }
}

fn sort_diagnostics(d: &mut [UiScreenDiagnostic]) {
    d.sort_by(|a, b| {
        (&a.file, &a.code, &a.widget_id, &a.message).cmp(&(
            &b.file,
            &b.code,
            &b.widget_id,
            &b.message,
        ))
    });
}

fn early_error_result(
    viewport: UiInspectViewport,
    diagnostics: Vec<UiScreenDiagnostic>,
) -> UiInspectResult {
    UiInspectResult {
        ok: false,
        screen_id: None,
        viewport,
        widget_bounds: Vec::new(),
        draw_command_count: 0,
        interactive_widgets: Vec::new(),
        diagnostics,
    }
}
