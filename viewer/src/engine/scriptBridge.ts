/**
 * Browser `WebAssembly.Instance` host bridge matching `aetheria:sim@0.2.0` / `ScriptHostApi`
 * (ADR-0010 §3–§4).
 */

export {
  ALL_SCRIPT_CAPABILITIES,
  CAPABILITY_ALIASES,
  DEFAULT_FUEL_PER_TICK,
  DEFAULT_MAX_CUES_PER_TICK,
  DEFAULT_MAX_EVENT_BYTES,
  DEFAULT_MAX_EVENTS_PER_TICK,
  DEFAULT_MAX_LINEAR_MEMORY_BYTES,
  DEFAULT_MAX_PATCHES_PER_TICK,
  DEFAULT_MAX_QUERY_RESULTS,
  DEFAULT_MAX_UI_SIGNALS_PER_TICK,
  ENTITY_ID_INVALID,
  HOST_MODULE_NAME,
  ScriptHostError,
  WIT_PACKAGE,
  defaultScriptLimits,
  parseScriptCapability,
  type QueuedScriptIntent,
  type RunScriptModuleOptions,
  type ScriptAabb,
  type ScriptBusEvent,
  type ScriptCapabilitiesReport,
  type ScriptCapability,
  type ScriptCapabilityAlias,
  type ScriptCapabilityInput,
  type ScriptCanonicalValidatedIntent,
  type ScriptCastShape,
  type ScriptComponentSchemaInfo,
  type ScriptEntityId,
  type ScriptErrorCode,
  type ScriptHostErrorDetails,
  type ScriptInputState,
  type ScriptIntent,
  type ScriptIntentValidateCandidate,
  type ScriptIntentValidateDiagnostic,
  type ScriptIntentValidateInput,
  type ScriptIntentValidateReport,
  type ScriptLimits,
  type ScriptModuleMeta,
  type ScriptRaycastHit,
  type ScriptShapeCastHit,
  type ScriptTickOutput,
  type ScriptVec2,
  type ScriptViolation,
  type ScriptWorldView,
} from './scriptBridge/types';

export {
  canonicalizeF32,
  canonicalizeJsonValue,
  compareEntityIds,
  f32ToBitsHex,
  mergeAndSortScriptOutputs,
  sortCanonicalIntents,
  utf8ByteLength,
} from './scriptBridge/canonical';

export { ScriptHostSession } from './scriptBridge/session';
export { ScriptQueryBridge } from './scriptBridge/queryBridge';
export { runScriptModuleWithHost } from './scriptBridge/runner';
