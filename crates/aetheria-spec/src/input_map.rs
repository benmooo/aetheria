//! `input.toml` declarative action-map schema and validation.
//!
//! Maps abstract gameplay action names to bit indices `0..32` in `InputFrameV2::action_bits`
//! and default keyboard / mouse / gamepad bindings (ADR-0009 §6.1, Execution Spec §2.4).

use std::collections::{BTreeMap, BTreeSet};

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::diagnostic::{Diagnostic, DiagnosticSeverity, find_line_col};

/// Supported `input.toml` schema version.
pub const SUPPORTED_INPUT_MAP_VERSION: u32 = 2;

/// Number of addressable action bits in a `u32` action mask (`0..32`).
pub const MAX_ACTION_BITS: u8 = 32;

/// Root `input.toml` action-map document.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct InputActionMapSpec {
    /// Action-map schema version (must equal [`SUPPORTED_INPUT_MAP_VERSION`]).
    pub version: u32,
    /// Named actions keyed by abstract action ID (e.g., `"primary"`, `"dash"`, `"jump"`).
    #[serde(default)]
    pub actions: BTreeMap<String, InputActionDef>,
}

/// Single action binding entry inside `[actions]` of `input.toml`.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct InputActionDef {
    /// Bit index in `0..32` within `InputFrameV2::action_bits`.
    pub bit: u8,
    /// Default keyboard and mouse binding identifiers (e.g., `"Space"`, `"MouseLeft"`).
    #[serde(default)]
    pub keys: Vec<String>,
    /// Default gamepad binding identifiers (e.g., `"South"`, `"RightTrigger"`).
    #[serde(default)]
    pub gamepad: Vec<String>,
}

impl InputActionMapSpec {
    /// Returns the default roguelike action mapping aligned with legacy v1 `BUTTON_*` bit positions.
    #[must_use]
    pub fn default_roguelike() -> Self {
        let mut actions = BTreeMap::new();
        actions.insert(
            "primary".to_string(),
            InputActionDef {
                bit: 0,
                keys: vec!["J".to_string(), "MouseLeft".to_string()],
                gamepad: vec!["South".to_string(), "RightTrigger".to_string()],
            },
        );
        actions.insert(
            "secondary".to_string(),
            InputActionDef {
                bit: 1,
                keys: vec!["K".to_string(), "MouseRight".to_string()],
                gamepad: vec!["West".to_string(), "LeftTrigger".to_string()],
            },
        );
        actions.insert(
            "dash".to_string(),
            InputActionDef {
                bit: 2,
                keys: vec!["Space".to_string(), "Shift".to_string()],
                gamepad: vec!["East".to_string(), "LeftShoulder".to_string()],
            },
        );
        actions.insert(
            "interact".to_string(),
            InputActionDef {
                bit: 3,
                keys: vec!["E".to_string()],
                gamepad: vec!["North".to_string()],
            },
        );
        actions.insert(
            "use_item".to_string(),
            InputActionDef {
                bit: 4,
                keys: vec!["Q".to_string()],
                gamepad: vec!["RightShoulder".to_string()],
            },
        );
        actions.insert(
            "pause".to_string(),
            InputActionDef {
                bit: 31,
                keys: vec!["Escape".to_string()],
                gamepad: vec!["Start".to_string()],
            },
        );
        Self {
            version: SUPPORTED_INPUT_MAP_VERSION,
            actions,
        }
    }

    /// Returns the `u32` bitmask for `action_name`, or `None` if unknown or out of range.
    #[must_use]
    pub fn mask_for(&self, action_name: &str) -> Option<u32> {
        let def = self.actions.get(action_name)?;
        if def.bit < MAX_ACTION_BITS {
            Some(1u32 << def.bit)
        } else {
            None
        }
    }

    /// Returns the action name bound to `bit`, if any.
    #[must_use]
    pub fn action_name_for_bit(&self, bit: u8) -> Option<&str> {
        self.actions
            .iter()
            .find(|(_, def)| def.bit == bit)
            .map(|(name, _)| name.as_str())
    }

    /// Returns active action names for `action_bits` sorted ascending by bit index.
    #[must_use]
    pub fn active_actions(&self, action_bits: u32) -> Vec<&str> {
        let mut active: Vec<(u8, &str)> = self
            .actions
            .iter()
            .filter_map(|(name, def)| {
                if def.bit < MAX_ACTION_BITS && (action_bits & (1u32 << def.bit)) != 0 {
                    Some((def.bit, name.as_str()))
                } else {
                    None
                }
            })
            .collect();
        active.sort_by_key(|(bit, name)| (*bit, *name));
        active.into_iter().map(|(_, name)| name).collect()
    }

    /// Resolves currently held keyboard/mouse and gamepad identifiers into a `u32` action mask.
    #[must_use]
    pub fn resolve_action_bits(&self, pressed_keys: &[&str], pressed_gamepad: &[&str]) -> u32 {
        let mut bits = 0u32;
        for def in self.actions.values() {
            if def.bit >= MAX_ACTION_BITS {
                continue;
            }
            let key_hit = def
                .keys
                .iter()
                .any(|binding| pressed_keys.contains(&binding.as_str()));
            let pad_hit = def
                .gamepad
                .iter()
                .any(|binding| pressed_gamepad.contains(&binding.as_str()));
            if key_hit || pad_hit {
                bits |= 1u32 << def.bit;
            }
        }
        bits
    }
}

/// Parses an `input.toml` document into an [`InputActionMapSpec`].
pub fn parse_input_action_map(source: &str) -> Result<InputActionMapSpec, toml::de::Error> {
    toml::from_str::<InputActionMapSpec>(source)
}

/// Validates an [`InputActionMapSpec`], checking version, action bit range `0..32`,
/// uniqueness of bit positions across all actions, and binding hygiene.
pub fn validate_input_action_map(
    file: &str,
    source: &str,
    spec: &InputActionMapSpec,
    out: &mut Vec<Diagnostic>,
) {
    if spec.version != SUPPORTED_INPUT_MAP_VERSION {
        let (line, col) = find_line_col(source, "version");
        out.push(Diagnostic::new(
            file,
            line,
            col,
            "unsupported_input_map_version",
            DiagnosticSeverity::Error,
            format!(
                "Unsupported input.toml version {} (expected {SUPPORTED_INPUT_MAP_VERSION}).",
                spec.version
            ),
            format!("Set `version = {SUPPORTED_INPUT_MAP_VERSION}` at the top of input.toml."),
        ));
    }

    if spec.actions.is_empty() {
        let (line, col) = find_line_col(source, "[actions]");
        out.push(Diagnostic::new(
            file,
            line,
            col,
            "empty_input_actions",
            DiagnosticSeverity::Warn,
            "input.toml declares no entries under [actions].",
            "Define at least one gameplay action binding under [actions].",
        ));
    }

    let mut used_bits: BTreeMap<u8, &str> = BTreeMap::new();
    for (name, def) in &spec.actions {
        let (line, col) = find_line_col(source, name);
        if name.trim().is_empty() {
            out.push(Diagnostic::new(
                file,
                line,
                col,
                "invalid_action_name",
                DiagnosticSeverity::Error,
                "Action name under [actions] must not be empty.",
                "Use a non-empty identifier such as `primary` or `jump`.",
            ));
        }

        if def.bit >= MAX_ACTION_BITS {
            out.push(Diagnostic::new(
                file,
                line,
                col,
                "action_bit_out_of_range",
                DiagnosticSeverity::Error,
                format!(
                    "Action `{name}` uses bit {}, outside valid range 0..{MAX_ACTION_BITS}.",
                    def.bit
                ),
                format!("Assign a unique bit index in 0..{MAX_ACTION_BITS}."),
            ));
        } else if let Some(&other) = used_bits.get(&def.bit) {
            out.push(Diagnostic::new(
                file,
                line,
                col,
                "duplicate_action_bit",
                DiagnosticSeverity::Error,
                format!(
                    "Action `{name}` reuses bit {} already assigned to `{other}`.",
                    def.bit
                ),
                "Assign a unique bit position in 0..32 to each action.",
            ));
        } else {
            used_bits.insert(def.bit, name.as_str());
        }

        let mut seen_keys: BTreeSet<&str> = BTreeSet::new();
        for key in &def.keys {
            if key.trim().is_empty() {
                out.push(Diagnostic::new(
                    file,
                    line,
                    col,
                    "invalid_key_binding",
                    DiagnosticSeverity::Error,
                    format!("Action `{name}` contains an empty key binding."),
                    "Remove empty strings from `keys` or specify a valid key name.",
                ));
            } else if !seen_keys.insert(key.as_str()) {
                out.push(Diagnostic::new(
                    file,
                    line,
                    col,
                    "duplicate_action_binding",
                    DiagnosticSeverity::Warn,
                    format!("Action `{name}` repeats key binding `{key}`."),
                    "Remove the duplicate key entry from `keys`.",
                ));
            }
        }

        let mut seen_pads: BTreeSet<&str> = BTreeSet::new();
        for pad in &def.gamepad {
            if pad.trim().is_empty() {
                out.push(Diagnostic::new(
                    file,
                    line,
                    col,
                    "invalid_gamepad_binding",
                    DiagnosticSeverity::Error,
                    format!("Action `{name}` contains an empty gamepad binding."),
                    "Remove empty strings from `gamepad` or specify a valid button name.",
                ));
            } else if !seen_pads.insert(pad.as_str()) {
                out.push(Diagnostic::new(
                    file,
                    line,
                    col,
                    "duplicate_action_binding",
                    DiagnosticSeverity::Warn,
                    format!("Action `{name}` repeats gamepad binding `{pad}`."),
                    "Remove the duplicate button entry from `gamepad`.",
                ));
            }
        }
    }
}
