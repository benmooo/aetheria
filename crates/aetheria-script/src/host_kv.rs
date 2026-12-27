//! Bounded, capability-gated key-value host operations executed through [`ScriptHostCore`].

use crate::host_api::ScriptHostCore;
use crate::types::{ScriptCapability, ScriptError};

/// Fuel cost charged per `kv_get` call.
pub(crate) const KV_GET_FUEL_COST: u64 = 2;

/// Fuel cost charged per `kv_set` call.
pub(crate) const KV_SET_FUEL_COST: u64 = 4;

pub(crate) fn exec_kv_get(
    core: &mut ScriptHostCore,
    key: &str,
) -> Result<Option<Vec<u8>>, ScriptError> {
    core.require_capability(ScriptCapability::ReadWorld)?;
    core.consume_fuel(KV_GET_FUEL_COST)?;
    Ok(core.kv_store().script_kv_get(key).map(<[u8]>::to_vec))
}

pub(crate) fn exec_kv_set(
    core: &mut ScriptHostCore,
    key: &str,
    value: &[u8],
) -> Result<(), ScriptError> {
    core.require_capability(ScriptCapability::MutateWorld)?;
    core.consume_fuel(KV_SET_FUEL_COST)?;
    core.kv_store_mut()
        .script_kv_set(key, value.to_vec())
        .map(|_| ())
        .map_err(|err| ScriptError::ValidationFailed(err.to_string()))
}
