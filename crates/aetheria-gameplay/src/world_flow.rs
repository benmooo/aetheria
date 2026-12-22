//! Deterministic world-flow state machines: room/level transitions, doors, gates,
//! switches, checkpoints, and dialogue trigger FSMs.

use std::collections::{BTreeMap, BTreeSet};

use aetheria_math::{Vec2, canonicalize_f32};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::error::GameplayError;
use crate::inventory_economy::KeyringMask;

/// Configuration defaults for world-flow subsystems.
#[derive(Copy, Clone, Debug, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct WorldFlowConfig {
    /// Ticks between revealing characters in dialogue typewriter mode (`0` = instant).
    pub dialogue_chars_per_tick_interval: u32,
    /// Cooldown ticks after closing dialogue before re-triggering.
    pub dialogue_retrigger_cooldown_ticks: u32,
}

impl Default for WorldFlowConfig {
    fn default() -> Self {
        Self {
            dialogue_chars_per_tick_interval: 1,
            dialogue_retrigger_cooldown_ticks: 15,
        }
    }
}

impl WorldFlowConfig {
    /// Validates world-flow configuration.
    pub fn validate(&self) -> Result<(), GameplayError> {
        Ok(())
    }
}

/// Pending room or level transition request emitted by a door or goal gate.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct LevelTransitionRequest {
    /// Target level ID (matches `levels/*.toml` or room registry).
    pub target_level: String,
    /// Spawn marker name inside the destination level.
    pub entry_spawn: String,
    /// Human-readable trigger reason (e.g., `"goal_gate"`, `"door_exit"`).
    pub reason: String,
}

/// Switch activation behavior.
#[derive(
    Copy, Clone, Debug, Eq, PartialEq, Ord, PartialOrd, Hash, Serialize, Deserialize, JsonSchema,
)]
pub enum SwitchMode {
    /// Toggles active/inactive on each interaction.
    Toggle,
    /// Activates once and stays latched on.
    OneShot,
    /// Remains active only while pressed/held.
    Momentary,
}

/// Switch state tracked in [`WorldFlowState`].
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct SwitchState {
    /// Stable switch identifier.
    pub id: String,
    /// Activation behavior.
    pub mode: SwitchMode,
    /// Whether the switch is currently active.
    pub active: bool,
}

/// Logic rule linking switches to a [`GateState`].
#[derive(
    Copy, Clone, Debug, Eq, PartialEq, Ord, PartialOrd, Hash, Serialize, Deserialize, JsonSchema,
)]
pub enum GateLogic {
    /// Every linked switch must be active.
    All,
    /// At least one linked switch must be active.
    Any,
}

/// Gate controlled by linked switches.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct GateState {
    /// Stable gate identifier.
    pub id: String,
    /// Required switch IDs.
    pub required_switches: Vec<String>,
    /// Combination logic (`All` or `Any`).
    pub logic: GateLogic,
    /// Current open state.
    pub is_open: bool,
}

/// Door optionally locked by a key bit in [`KeyringMask`] and/or leading to another level.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct DoorState {
    /// Stable door identifier.
    pub id: String,
    /// Optional key bit required to unlock.
    pub required_key_bit: Option<u8>,
    /// True once unlocked/opened.
    pub is_open: bool,
    /// Optional level transition triggered when passing through while open.
    pub target_level: Option<String>,
    /// Optional spawn marker in `target_level`.
    pub entry_spawn: Option<String>,
}

/// Checkpoint marker storing respawn coordinates.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct CheckpointState {
    /// Stable checkpoint identifier.
    pub id: String,
    /// Respawn world position `(x, y)`.
    pub spawn_pos: Vec2,
    /// True once activated by the player.
    pub activated: bool,
}

impl CheckpointState {
    /// Normalizes signed zeros.
    pub fn canonicalize(&mut self) {
        self.spawn_pos = self.spawn_pos.canonicalized();
    }
}

/// Single dialogue graph node.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct DialogueNode {
    /// Node identifier.
    pub id: String,
    /// Speaker display key or name.
    pub speaker: String,
    /// Localization key or text body.
    pub text: String,
    /// Ordered next-node choices (`label`, `next_node_id`). Empty ends dialogue.
    pub choices: Vec<(String, String)>,
}

/// Active/inactive state of the dialogue trigger FSM.
#[derive(Clone, Debug, Default, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
pub enum DialogueFsmState {
    /// No dialogue running.
    #[default]
    Inactive,
    /// Displaying a node with deterministic typewriter character reveal.
    Active {
        /// Active dialogue ID.
        dialogue_id: String,
        /// Current node ID.
        node_id: String,
        /// Characters revealed so far.
        visible_chars: u32,
        /// Total character count in the current node.
        total_chars: u32,
        /// Ticks elapsed toward revealing the next character.
        reveal_timer: u32,
    },
    /// Dialogue completed and cooling down before re-triggering.
    Cooldown {
        /// Remaining ticks before `Inactive`.
        remaining_ticks: u32,
    },
}

/// Authoritative world-flow container (`postcard`-compatible, sorted `BTreeMap`/`BTreeSet`).
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct WorldFlowState {
    /// Registered switches keyed by ID.
    pub switches: BTreeMap<String, SwitchState>,
    /// Registered switch-controlled gates keyed by ID.
    pub gates: BTreeMap<String, GateState>,
    /// Registered doors keyed by ID.
    pub doors: BTreeMap<String, DoorState>,
    /// Registered checkpoints keyed by ID.
    pub checkpoints: BTreeMap<String, CheckpointState>,
    /// Currently active checkpoint ID, if any.
    pub active_checkpoint: Option<String>,
    /// Visited room IDs.
    pub visited_rooms: BTreeSet<String>,
    /// Pending level transition request, consumed by host runtime.
    pub pending_transition: Option<LevelTransitionRequest>,
    /// Dialogue FSM state.
    pub dialogue: DialogueFsmState,
}

impl WorldFlowState {
    /// Activates/toggles a switch and re-evaluates all dependent gates.
    pub fn trigger_switch(
        &mut self,
        switch_id: &str,
        held: bool,
    ) -> Result<Vec<String>, GameplayError> {
        let sw = self
            .switches
            .get_mut(switch_id)
            .ok_or_else(|| GameplayError::WorldFlow(format!("unknown switch `{switch_id}`")))?;
        match sw.mode {
            SwitchMode::Toggle => {
                if held {
                    sw.active = !sw.active;
                }
            }
            SwitchMode::OneShot => {
                if held {
                    sw.active = true;
                }
            }
            SwitchMode::Momentary => {
                sw.active = held;
            }
        }
        Ok(self.evaluate_gates())
    }

    /// Re-evaluates all gates against current switch states; returns IDs of gates that changed.
    pub fn evaluate_gates(&mut self) -> Vec<String> {
        let mut changed = Vec::new();
        for (id, gate) in &mut self.gates {
            let open = if gate.required_switches.is_empty() {
                true
            } else {
                match gate.logic {
                    GateLogic::All => gate
                        .required_switches
                        .iter()
                        .all(|sid| self.switches.get(sid).is_some_and(|s| s.active)),
                    GateLogic::Any => gate
                        .required_switches
                        .iter()
                        .any(|sid| self.switches.get(sid).is_some_and(|s| s.active)),
                }
            };
            if gate.is_open != open {
                gate.is_open = open;
                changed.push(id.clone());
            }
        }
        changed
    }

    /// Attempts to unlock/open `door_id` using `keys`. Returns `Ok(true)` if opened or already open.
    pub fn try_open_door(
        &mut self,
        door_id: &str,
        keys: KeyringMask,
    ) -> Result<bool, GameplayError> {
        let door = self
            .doors
            .get_mut(door_id)
            .ok_or_else(|| GameplayError::WorldFlow(format!("unknown door `{door_id}`")))?;
        if door.is_open {
            if let Some(target_level) = &door.target_level {
                self.pending_transition = Some(LevelTransitionRequest {
                    target_level: target_level.clone(),
                    entry_spawn: door
                        .entry_spawn
                        .clone()
                        .unwrap_or_else(|| "default".to_string()),
                    reason: format!("door:{door_id}"),
                });
            }
            return Ok(true);
        }
        if let Some(bit) = door.required_key_bit
            && !keys.has(bit)
        {
            return Ok(false);
        }
        door.is_open = true;
        if let Some(target_level) = &door.target_level {
            self.pending_transition = Some(LevelTransitionRequest {
                target_level: target_level.clone(),
                entry_spawn: door
                    .entry_spawn
                    .clone()
                    .unwrap_or_else(|| "default".to_string()),
                reason: format!("door:{door_id}"),
            });
        }
        Ok(true)
    }

    /// Activates a checkpoint and sets it as the active respawn point.
    pub fn activate_checkpoint(&mut self, checkpoint_id: &str) -> Result<Vec2, GameplayError> {
        let cp = self.checkpoints.get_mut(checkpoint_id).ok_or_else(|| {
            GameplayError::WorldFlow(format!("unknown checkpoint `{checkpoint_id}`"))
        })?;
        cp.activated = true;
        let pos = cp.spawn_pos.canonicalized();
        self.active_checkpoint = Some(checkpoint_id.to_string());
        Ok(pos)
    }

    /// Returns the respawn coordinates of the active checkpoint, if any.
    #[must_use]
    pub fn active_spawn_pos(&self) -> Option<Vec2> {
        let id = self.active_checkpoint.as_ref()?;
        self.checkpoints
            .get(id)
            .map(|cp| cp.spawn_pos.canonicalized())
    }

    /// Requests a level transition (stored until consumed via [`Self::take_transition`]).
    pub fn request_transition(&mut self, req: LevelTransitionRequest) {
        self.pending_transition = Some(req);
    }

    /// Consumes and returns any pending [`LevelTransitionRequest`].
    pub fn take_transition(&mut self) -> Option<LevelTransitionRequest> {
        self.pending_transition.take()
    }

    /// Starts a dialogue FSM when currently `Inactive`.
    pub fn start_dialogue(
        &mut self,
        dialogue_id: &str,
        node: &DialogueNode,
        cfg: &WorldFlowConfig,
    ) -> bool {
        if !matches!(self.dialogue, DialogueFsmState::Inactive) {
            return false;
        }
        let total = node.text.chars().count() as u32;
        let visible = if cfg.dialogue_chars_per_tick_interval == 0 {
            total
        } else {
            0
        };
        self.dialogue = DialogueFsmState::Active {
            dialogue_id: dialogue_id.to_string(),
            node_id: node.id.clone(),
            visible_chars: visible,
            total_chars: total,
            reveal_timer: 0,
        };
        true
    }

    /// Advances the dialogue typewriter or cooldown timer by one tick.
    pub fn tick_dialogue(&mut self, cfg: &WorldFlowConfig) {
        match &mut self.dialogue {
            DialogueFsmState::Inactive => {}
            DialogueFsmState::Active {
                visible_chars,
                total_chars,
                reveal_timer,
                ..
            } => {
                if *visible_chars < *total_chars {
                    if cfg.dialogue_chars_per_tick_interval == 0 {
                        *visible_chars = *total_chars;
                    } else {
                        *reveal_timer = reveal_timer.saturating_add(1);
                        if *reveal_timer >= cfg.dialogue_chars_per_tick_interval {
                            *reveal_timer = 0;
                            *visible_chars = visible_chars.saturating_add(1).min(*total_chars);
                        }
                    }
                }
            }
            DialogueFsmState::Cooldown { remaining_ticks } => {
                *remaining_ticks = remaining_ticks.saturating_sub(1);
                if *remaining_ticks == 0 {
                    self.dialogue = DialogueFsmState::Inactive;
                }
            }
        }
    }

    /// Advances dialogue on confirm: finishes typewriter if revealing, moves to `next_node`
    /// if provided, or enters cooldown when ending.
    pub fn advance_dialogue(&mut self, next_node: Option<&DialogueNode>, cfg: &WorldFlowConfig) {
        let should_finish = match &mut self.dialogue {
            DialogueFsmState::Active {
                visible_chars,
                total_chars,
                ..
            } if *visible_chars < *total_chars => {
                *visible_chars = *total_chars;
                return;
            }
            DialogueFsmState::Active { .. } => true,
            _ => return,
        };

        if should_finish {
            if let Some(node) = next_node {
                let dialogue_id = match &self.dialogue {
                    DialogueFsmState::Active { dialogue_id, .. } => dialogue_id.clone(),
                    _ => String::new(),
                };
                let total = node.text.chars().count() as u32;
                let visible = if cfg.dialogue_chars_per_tick_interval == 0 {
                    total
                } else {
                    0
                };
                self.dialogue = DialogueFsmState::Active {
                    dialogue_id,
                    node_id: node.id.clone(),
                    visible_chars: visible,
                    total_chars: total,
                    reveal_timer: 0,
                };
            } else if cfg.dialogue_retrigger_cooldown_ticks > 0 {
                self.dialogue = DialogueFsmState::Cooldown {
                    remaining_ticks: cfg.dialogue_retrigger_cooldown_ticks,
                };
            } else {
                self.dialogue = DialogueFsmState::Inactive;
            }
        }
    }

    /// Normalizes all float fields inside checkpoints.
    pub fn canonicalize(&mut self) {
        for cp in self.checkpoints.values_mut() {
            cp.spawn_pos = Vec2::new(
                canonicalize_f32(cp.spawn_pos.x),
                canonicalize_f32(cp.spawn_pos.y),
            );
        }
    }
}
