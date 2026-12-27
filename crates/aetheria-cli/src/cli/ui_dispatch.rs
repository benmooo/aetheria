//! CLI dispatch for `aetheria ui validate` and `aetheria ui inspect`.

use std::process::ExitCode;

use aetheria_protocol::{CapabilitySet, ProtocolError, SessionManager};
use serde_json::Value;

use super::args::UiCommand;
use super::dispatch_core::{emit_error, exit_code_from_protocol, run_direct};

pub(super) fn dispatch_ui_command(
    sessions: &mut SessionManager,
    caps: &CapabilitySet,
    project: &str,
    json_mode: bool,
    command: UiCommand,
) -> ExitCode {
    match command {
        UiCommand::Validate {
            screen,
            ui_dir,
            screen_toml,
            locale_toml,
            locale,
            viewport_w,
            viewport_h,
            context_json,
            args,
        } => {
            let mut params = match parse_params_arg(&args.params, json_mode) {
                Ok(v) => v,
                Err(code) => return code,
            };
            if let Some(obj) = params.as_object_mut() {
                put_str(obj, "screen_path", screen);
                put_str(obj, "ui_dir", ui_dir);
                put_str(obj, "screen_toml", screen_toml);
                put_str(obj, "locale_toml", locale_toml);
                put_str(obj, "locale_path", locale);
                put_u32(obj, "viewport_w", viewport_w);
                put_u32(obj, "viewport_h", viewport_h);
                put_str(obj, "context_json", context_json);
            }
            let raw = serde_json::to_string(&params).unwrap_or_else(|_| "{}".to_string());
            run_direct(sessions, caps, project, json_mode, "ui.validate", &raw)
        }
        UiCommand::Inspect {
            screen,
            ui_dir,
            screen_toml,
            locale_toml,
            locale,
            viewport_w,
            viewport_h,
            context_json,
            args,
        } => {
            let mut params = match parse_params_arg(&args.params, json_mode) {
                Ok(v) => v,
                Err(code) => return code,
            };
            if let Some(obj) = params.as_object_mut() {
                put_str(obj, "screen_path", screen);
                put_str(obj, "ui_dir", ui_dir);
                put_str(obj, "screen_toml", screen_toml);
                put_str(obj, "locale_toml", locale_toml);
                put_str(obj, "locale_path", locale);
                put_u32(obj, "viewport_w", viewport_w);
                put_u32(obj, "viewport_h", viewport_h);
                put_str(obj, "context_json", context_json);
            }
            let raw = serde_json::to_string(&params).unwrap_or_else(|_| "{}".to_string());
            run_direct(sessions, caps, project, json_mode, "ui.inspect", &raw)
        }
    }
}

fn parse_params_arg(raw: &str, json_mode: bool) -> Result<Value, ExitCode> {
    serde_json::from_str(raw).map_err(|err| {
        let proto = ProtocolError::invalid_params(format!("Invalid --params JSON: {err}"));
        emit_error(json_mode, &proto);
        exit_code_from_protocol(proto.cli_exit_code)
    })
}

fn put_str(obj: &mut serde_json::Map<String, Value>, key: &str, value: Option<String>) {
    if let Some(v) = value {
        obj.insert(key.to_string(), Value::String(v));
    }
}

fn put_u32(obj: &mut serde_json::Map<String, Value>, key: &str, value: Option<u32>) {
    if let Some(v) = value {
        obj.insert(key.to_string(), Value::from(v));
    }
}
