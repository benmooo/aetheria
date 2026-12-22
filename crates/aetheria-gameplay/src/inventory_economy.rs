//! Deterministic inventory & economy helpers: bounded slots, stackable basis-point
//! currencies (`_bp`), 64-bit key bitmasks, and validated loot tables (`sum == 10000`).

use std::collections::BTreeMap;

use aetheria_math::{LOOT_WEIGHT_TOTAL, RngStream, RngSubsystem, Tick};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::error::GameplayError;

/// Default limits for bounded inventories.
#[derive(Copy, Clone, Debug, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct InventoryEconomyConfig {
    /// Maximum number of distinct item slots.
    pub max_slots: usize,
    /// Maximum stack count per slot.
    pub max_stack_per_slot: u32,
}

impl Default for InventoryEconomyConfig {
    fn default() -> Self {
        Self {
            max_slots: 24,
            max_stack_per_slot: 99,
        }
    }
}

impl InventoryEconomyConfig {
    /// Validates slot and stack caps.
    pub fn validate(&self) -> Result<(), GameplayError> {
        if self.max_slots == 0 {
            return Err(GameplayError::InvalidConfig {
                field: "inventory.max_slots".to_string(),
                reason: "must be > 0".to_string(),
            });
        }
        if self.max_stack_per_slot == 0 {
            return Err(GameplayError::InvalidConfig {
                field: "inventory.max_stack_per_slot".to_string(),
                reason: "must be > 0".to_string(),
            });
        }
        Ok(())
    }
}

/// 64-bit key bitmask (`bit 0..63`) for deterministic key/token gating.
#[derive(
    Copy,
    Clone,
    Debug,
    Default,
    Eq,
    PartialEq,
    Ord,
    PartialOrd,
    Hash,
    Serialize,
    Deserialize,
    JsonSchema,
)]
pub struct KeyringMask(pub u64);

impl KeyringMask {
    /// Empty keyring with zero keys.
    pub const EMPTY: Self = Self(0);

    /// Grants key bit `bit` (no-op if `bit >= 64`).
    pub fn grant(&mut self, bit: u8) {
        if bit < 64 {
            self.0 |= 1u64 << bit;
        }
    }

    /// Revokes key bit `bit` (no-op if `bit >= 64`).
    pub fn revoke(&mut self, bit: u8) {
        if bit < 64 {
            self.0 &= !(1u64 << bit);
        }
    }

    /// Returns `true` if key bit `bit` is present.
    #[inline]
    #[must_use]
    pub const fn has(self, bit: u8) -> bool {
        bit < 64 && (self.0 & (1u64 << bit)) != 0
    }

    /// Returns `true` if all bits in `required` are held.
    #[inline]
    #[must_use]
    pub const fn has_all(self, required: Self) -> bool {
        (self.0 & required.0) == required.0
    }

    /// Returns `true` if any bit in `mask` is held.
    #[inline]
    #[must_use]
    pub const fn has_any(self, mask: Self) -> bool {
        (self.0 & mask.0) != 0
    }

    /// Number of distinct keys currently held.
    #[inline]
    #[must_use]
    pub const fn count(self) -> u32 {
        self.0.count_ones()
    }
}

/// Multi-currency ledger stored strictly in non-negative integer basis points (`_bp`).
#[derive(Clone, Debug, Default, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct CurrencyLedger {
    /// Balances keyed canonically by currency ID (e.g., `"gold"`, `"shards"`).
    pub balances_bp: BTreeMap<String, i64>,
}

impl CurrencyLedger {
    /// Returns the current balance in `_bp` (`0` if absent).
    #[must_use]
    pub fn balance(&self, currency: &str) -> i64 {
        self.balances_bp.get(currency).copied().unwrap_or(0)
    }

    /// Credits a non-negative amount in `_bp`.
    pub fn credit(&mut self, currency: &str, amount_bp: i64) -> Result<i64, GameplayError> {
        if amount_bp < 0 {
            return Err(GameplayError::Inventory(format!(
                "negative credit {amount_bp} for currency `{currency}`"
            )));
        }
        let entry = self.balances_bp.entry(currency.to_string()).or_insert(0);
        *entry = entry.saturating_add(amount_bp);
        Ok(*entry)
    }

    /// Attempts to spend `amount_bp`; returns error if insufficient funds or negative amount.
    pub fn debit(&mut self, currency: &str, amount_bp: i64) -> Result<i64, GameplayError> {
        if amount_bp < 0 {
            return Err(GameplayError::Inventory(format!(
                "negative debit {amount_bp} for currency `{currency}`"
            )));
        }
        let current = self.balance(currency);
        if current < amount_bp {
            return Err(GameplayError::Inventory(format!(
                "insufficient `{currency}`: have {current}_bp, need {amount_bp}_bp"
            )));
        }
        let next = current - amount_bp;
        self.balances_bp.insert(currency.to_string(), next);
        Ok(next)
    }
}

/// Bounded slot-based inventory with stackable items, currencies (`_bp`), and key bitmask.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct BoundedInventory {
    /// Maximum number of distinct occupied slots.
    pub max_slots: usize,
    /// Maximum quantity per item slot.
    pub max_stack_per_slot: u32,
    /// Item quantities sorted deterministically by item ID.
    pub slots: BTreeMap<String, u32>,
    /// Multi-currency ledger in `_bp`.
    pub currencies: CurrencyLedger,
    /// Held key bitmask.
    pub keys: KeyringMask,
}

impl BoundedInventory {
    /// Creates an empty bounded inventory from `cfg`.
    #[must_use]
    pub fn new(cfg: &InventoryEconomyConfig) -> Self {
        Self {
            max_slots: cfg.max_slots,
            max_stack_per_slot: cfg.max_stack_per_slot,
            slots: BTreeMap::new(),
            currencies: CurrencyLedger::default(),
            keys: KeyringMask::EMPTY,
        }
    }

    /// Returns the quantity held for `item_id`.
    #[must_use]
    pub fn count(&self, item_id: &str) -> u32 {
        self.slots.get(item_id).copied().unwrap_or(0)
    }

    /// Number of currently occupied slots.
    #[must_use]
    pub fn used_slots(&self) -> usize {
        self.slots.len()
    }

    /// Adds up to `qty` of `item_id`, returning the actual quantity added (respects caps).
    pub fn add_item(&mut self, item_id: &str, qty: u32) -> Result<u32, GameplayError> {
        if qty == 0 {
            return Ok(0);
        }
        if let Some(current) = self.slots.get_mut(item_id) {
            let room = self.max_stack_per_slot.saturating_sub(*current);
            let added = qty.min(room);
            *current = current.saturating_add(added);
            Ok(added)
        } else if self.slots.len() < self.max_slots {
            let added = qty.min(self.max_stack_per_slot);
            self.slots.insert(item_id.to_string(), added);
            Ok(added)
        } else {
            Err(GameplayError::Inventory(format!(
                "inventory full ({}/{} slots) while adding `{item_id}`",
                self.slots.len(),
                self.max_slots
            )))
        }
    }

    /// Removes `qty` of `item_id`, removing the slot entry if count reaches zero.
    pub fn remove_item(&mut self, item_id: &str, qty: u32) -> Result<u32, GameplayError> {
        if qty == 0 {
            return Ok(self.count(item_id));
        }
        let current = self.count(item_id);
        if current < qty {
            return Err(GameplayError::Inventory(format!(
                "insufficient `{item_id}`: have {current}, need {qty}"
            )));
        }
        let next = current - qty;
        if next == 0 {
            self.slots.remove(item_id);
        } else {
            self.slots.insert(item_id.to_string(), next);
        }
        Ok(next)
    }
}

/// Single weighted loot drop entry (`weight_bp` out of `10_000`).
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct LootEntry {
    /// Item ID (or `"none"` to indicate no drop).
    pub item_id: String,
    /// Quantity dropped when selected.
    pub quantity: u32,
    /// Basis-point weight (`> 0`).
    pub weight_bp: i64,
}

/// Deterministic loot table whose entry weights must sum to `LOOT_WEIGHT_TOTAL` (`10_000`).
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct LootTable {
    /// Stable loot table identifier.
    pub table_id: String,
    /// Ordered weighted entries.
    pub entries: Vec<LootEntry>,
}

/// Validates that `table.entries` is non-empty, all weights are positive, and `sum == 10000`.
pub fn validate_loot_table(table: &LootTable) -> Result<(), GameplayError> {
    if table.entries.is_empty() {
        return Err(GameplayError::InvalidLootTable {
            table_id: table.table_id.clone(),
            reason: "entries must not be empty".to_string(),
        });
    }
    let mut sum = 0i64;
    for entry in &table.entries {
        if entry.weight_bp <= 0 {
            return Err(GameplayError::InvalidLootTable {
                table_id: table.table_id.clone(),
                reason: format!(
                    "entry `{}` has non-positive weight {}",
                    entry.item_id, entry.weight_bp
                ),
            });
        }
        sum = sum.saturating_add(entry.weight_bp);
    }
    if sum != LOOT_WEIGHT_TOTAL {
        return Err(GameplayError::InvalidLootTable {
            table_id: table.table_id.clone(),
            reason: format!("weights sum to {sum}, expected {LOOT_WEIGHT_TOTAL}"),
        });
    }
    Ok(())
}

/// Performs a deterministic loot roll using `RngSubsystem::Loot`.
///
/// Returns `Ok(None)` when the rolled entry is `"none"`.
pub fn roll_loot(
    table: &LootTable,
    world_seed: u64,
    tick: Tick,
    stream_salt: u64,
) -> Result<Option<(String, u32)>, GameplayError> {
    validate_loot_table(table)?;
    let mut rng = RngStream::new(
        world_seed,
        RngSubsystem::Loot,
        Tick::new(tick.0.wrapping_add(stream_salt)),
    );
    let roll = rng.gen_range_u32(0..LOOT_WEIGHT_TOTAL as u32) as i64;
    let mut acc = 0i64;
    for entry in &table.entries {
        acc = acc.saturating_add(entry.weight_bp);
        if roll < acc {
            return if entry.item_id == "none" {
                Ok(None)
            } else {
                Ok(Some((entry.item_id.clone(), entry.quantity)))
            };
        }
    }
    Ok(None)
}
