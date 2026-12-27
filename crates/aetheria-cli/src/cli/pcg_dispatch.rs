//! CLI dispatch for `aetheria pcg generate`.

use std::process::ExitCode;

use aetheria_protocol::{CapabilitySet, ProtocolError, SessionManager};
use serde_json::Value;

use super::args::{PcgCommand, PcgCommand::Generate};
use super::dispatch_core::{emit_error, exit_code_from_protocol, run_direct};

pub(super) fn dispatch_pcg_command(
    sessions: &mut SessionManager,
    caps: &CapabilitySet,
    project: &str,
    json_mode: bool,
    command: PcgCommand,
) -> ExitCode {
    match command {
        Generate {
            algorithm,
            seed,
            width,
            height,
            boundary,
            max_backtracks,
            min_leaf_size,
            max_depth,
            room_margin,
            min_room_size,
            no_verify_reachability,
            args,
        } => {
            let mut params: Value = match serde_json::from_str(&args.params) {
                Ok(value) => value,
                Err(err) => {
                    let proto =
                        ProtocolError::invalid_params(format!("Invalid --params JSON: {err}"));
                    emit_error(json_mode, &proto);
                    return exit_code_from_protocol(proto.cli_exit_code);
                }
            };
            if let Some(obj) = params.as_object_mut() {
                if let Some(value) = algorithm {
                    obj.insert("algorithm".to_string(), Value::String(value));
                }
                if let Some(value) = seed {
                    obj.insert("seed".to_string(), Value::from(value));
                }
                if let Some(value) = width {
                    obj.insert("width".to_string(), Value::from(value));
                }
                if let Some(value) = height {
                    obj.insert("height".to_string(), Value::from(value));
                }
                if let Some(value) = boundary {
                    obj.insert("boundary".to_string(), Value::String(value));
                }
                if let Some(value) = max_backtracks {
                    obj.insert("max_backtracks".to_string(), Value::from(value));
                }
                if let Some(value) = min_leaf_size {
                    obj.insert("min_leaf_size".to_string(), Value::from(value));
                }
                if let Some(value) = max_depth {
                    obj.insert("max_depth".to_string(), Value::from(value));
                }
                if let Some(value) = room_margin {
                    obj.insert("room_margin".to_string(), Value::from(value));
                }
                if let Some(value) = min_room_size {
                    obj.insert("min_room_size".to_string(), Value::from(value));
                }
                if no_verify_reachability {
                    obj.insert("verify_reachability".to_string(), Value::Bool(false));
                }
            }
            let raw = serde_json::to_string(&params).unwrap_or_else(|_| "{}".to_string());
            run_direct(sessions, caps, project, json_mode, "pcg.generate", &raw)
        }
    }
}
