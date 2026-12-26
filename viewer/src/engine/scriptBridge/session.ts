import {
  canonicalizeF32,
  canonicalizeJsonValue,
  compareEntityIds,
  ruleIdForError,
  sortCanonicalIntents,
  targetEntityOf,
  utf8ByteLength,
} from './canonical';
import { buildHostImports } from './hostImports';
import {
  execQueryRaycast,
  execQueryShapecast,
  execReadBusEvents,
  type QueryBridgeContext,
} from './queryBridge';
import {
  defaultScriptLimits,
  parseScriptCapability,
  ScriptHostError,
  type QueuedScriptIntent,
  type ScriptAabb,
  type ScriptBusEvent,
  type ScriptCapability,
  type ScriptCastShape,
  type ScriptEntityId,
  type ScriptInputState,
  type ScriptIntent,
  type ScriptLimits,
  type ScriptModuleMeta,
  type ScriptRaycastHit,
  type ScriptShapeCastHit,
  type ScriptTickOutput,
  type ScriptVec2,
  type ScriptViolation,
  type ScriptWorldView,
} from './types';

/**
 * Stateful per-invocation host session implementing `aetheria:sim@0.2.0` / `ScriptHostApi`.
 *
 * Mirrors `crates/aetheria-script/src/host_api.rs` (`ScriptHostCore` + `ScriptApiSession`).
 */
export class ScriptHostSession {
  readonly moduleId: string;
  readonly scriptPriority: number;
  readonly tick: number;
  readonly limits: ScriptLimits;
  readonly fuelBudget: number;

  private readonly capabilities: Set<ScriptCapability>;
  private readonly world: ScriptWorldView;

  private _fuelConsumed = 0;
  private eventsEmitted = 0;
  private cuesEmitted = 0;
  private uiSignalsEmitted = 0;
  private patchesEmitted = 0;
  private nextInvocationOrder = 0;
  private pendingIntents: QueuedScriptIntent[] = [];
  private violations: ScriptViolation[] = [];
  private firstError: ScriptHostError | null = null;

  constructor(
    meta: ScriptModuleMeta,
    world: ScriptWorldView,
    tick: number,
    limitsOverrides: Partial<ScriptLimits> = {},
  ) {
    this.moduleId = meta.module_id;
    this.scriptPriority = meta.script_priority ?? 0;
    this.tick = tick;
    this.limits = defaultScriptLimits(limitsOverrides);
    this.fuelBudget =
      meta.fuel_per_tick > 0 ? Math.floor(meta.fuel_per_tick) : this.limits.default_fuel_per_tick;
    this.world = world;
    this.capabilities = new Set<ScriptCapability>();
    for (const raw of meta.capabilities) {
      const parsed = parseScriptCapability(raw);
      if (parsed) {
        this.capabilities.add(parsed);
      }
    }
  }

  get fuelConsumed(): number {
    return this._fuelConsumed;
  }

  /** Accounts `amount` fuel units; throws `script_fuel_exhausted` if budget is exceeded. */
  consumeFuel(amount: number): void {
    const inc = Math.max(0, Math.floor(amount));
    const next = this._fuelConsumed + inc;
    if (next > this.fuelBudget) {
      this._fuelConsumed = next;
      const err = new ScriptHostError(
        'script_fuel_exhausted',
        `script_fuel_exhausted: module \`${this.moduleId}\` at tick ${this.tick} consumed ${next}/${this.fuelBudget}`,
        { fuelConsumed: next, fuelBudget: this.fuelBudget },
      );
      this.recordViolation('script_fuel_exhausted', err.message);
      this.captureFirstError(err);
      throw err;
    }
    this._fuelConsumed = next;
  }

  private captureFirstError(err: ScriptHostError): void {
    if (!this.firstError) {
      this.firstError = err;
    }
  }

  private fail(err: ScriptHostError): never {
    this.captureFirstError(err);
    throw err;
  }

  private recordViolation(ruleId: string, detail: string): void {
    this.violations.push({
      rule_id: ruleId,
      module_id: this.moduleId,
      tick: this.tick,
      fuel_consumed: this._fuelConsumed,
      detail,
    });
  }

  private requireCapability(cap: ScriptCapability): void {
    if (!this.capabilities.has(cap)) {
      this.fail(
        new ScriptHostError(
          'ERR_CAPABILITY_DENIED',
          `ERR_CAPABILITY_DENIED: module \`${this.moduleId}\` lacks capability \`${cap}\``,
          { capability: cap },
        ),
      );
    }
  }

  private validateF32(value: number, field: string): number {
    try {
      return canonicalizeF32(value, field);
    } catch (e) {
      if (e instanceof ScriptHostError) {
        this.recordViolation('script_invalid_float', e.message);
        this.fail(e);
      }
      throw e;
    }
  }

  private validateVec2(v: ScriptVec2, field: string): ScriptVec2 {
    return {
      x: this.validateF32(v.x, `${field}.x`),
      y: this.validateF32(v.y, `${field}.y`),
    };
  }

  private validateAabb(bounds: ScriptAabb, field: string): ScriptAabb {
    const min_x = this.validateF32(bounds.min_x, `${field}.min_x`);
    const min_y = this.validateF32(bounds.min_y, `${field}.min_y`);
    const max_x = this.validateF32(bounds.max_x, `${field}.max_x`);
    const max_y = this.validateF32(bounds.max_y, `${field}.max_y`);
    if (min_x > max_x || min_y > max_y) {
      this.fail(
        new ScriptHostError(
          'ERR_INVALID_SCRIPT',
          `${field} has inverted bounds (${min_x},${min_y})..(${max_x},${max_y})`,
          { field },
        ),
      );
    }
    return { min_x, min_y, max_x, max_y };
  }

  private validateJsonSize(payload: string): void {
    const bytes = utf8ByteLength(payload);
    if (bytes > this.limits.max_event_bytes) {
      this.fail(
        new ScriptHostError(
          'ERR_PAYLOAD_TOO_LARGE',
          `ERR_PAYLOAD_TOO_LARGE: payload ${bytes} bytes exceeds limit ${this.limits.max_event_bytes}`,
        ),
      );
    }
  }

  private pushIntent(intent: ScriptIntent): void {
    const invocationOrder = this.nextInvocationOrder;
    this.nextInvocationOrder += 1;
    this.pendingIntents.push({
      script_priority: this.scriptPriority,
      invocation_order: invocationOrder,
      entity_id: targetEntityOf(intent),
      intent,
    });
  }

  get_pos(id: ScriptEntityId): ScriptVec2 | null {
    this.requireCapability('read_world');
    this.consumeFuel(1);
    const pos = this.world.get_pos?.(id) ?? null;
    if (!pos) return null;
    return {
      x: canonicalizeF32(pos.x, 'get_pos.x'),
      y: canonicalizeF32(pos.y, 'get_pos.y'),
    };
  }

  get_hp_bp(id: ScriptEntityId): number | bigint | null {
    this.requireCapability('read_world');
    this.consumeFuel(1);
    return this.world.get_hp_bp?.(id) ?? null;
  }

  get_input(playerId: number): ScriptInputState | null {
    this.requireCapability('read_world');
    this.consumeFuel(1);
    if (!Number.isInteger(playerId) || playerId < 0 || playerId > 255) {
      this.fail(
        new ScriptHostError(
          'ERR_INVALID_SCRIPT',
          `get_input player_id ${playerId} exceeds u8::MAX`,
          { field: 'get_input.player_id' },
        ),
      );
    }
    return this.world.get_input?.(playerId) ?? null;
  }

  get_component_json(id: ScriptEntityId, component: string): string | null {
    this.requireCapability('read_world');
    this.consumeFuel(2);
    return this.world.get_component_json?.(id, component) ?? null;
  }

  query_radius(center: ScriptVec2, radius: number, tag: string, maxResults: number): ScriptEntityId[] {
    this.requireCapability('read_world');
    this.consumeFuel(4);
    const normCenter = this.validateVec2(center, 'query_radius.center');
    const normRadius = this.validateF32(radius, 'query_radius.radius');
    if (normRadius < 0) {
      this.fail(
        new ScriptHostError(
          'ERR_INVALID_SCRIPT',
          'query_radius radius must be non-negative',
          { field: 'query_radius.radius' },
        ),
      );
    }
    const clampedMax = Math.min(Math.max(0, maxResults >>> 0), this.limits.max_query_results);
    const results = [...(this.world.query_radius?.(normCenter, normRadius, tag, clampedMax) ?? [])];
    results.sort(compareEntityIds);
    return results.slice(0, clampedMax);
  }

  query_aabb(bounds: ScriptAabb, tag: string, maxResults: number): ScriptEntityId[] {
    this.requireCapability('read_world');
    this.consumeFuel(4);
    const normBounds = this.validateAabb(bounds, 'query_aabb.bounds');
    const clampedMax = Math.min(Math.max(0, maxResults >>> 0), this.limits.max_query_results);
    const results = [...(this.world.query_aabb?.(normBounds, tag, clampedMax) ?? [])];
    results.sort(compareEntityIds);
    return results.slice(0, clampedMax);
  }

  query_tag(tag: string, maxResults: number): ScriptEntityId[] {
    this.requireCapability('read_world');
    this.consumeFuel(4);
    const clampedMax = Math.min(Math.max(0, maxResults >>> 0), this.limits.max_query_results);
    const results = [...(this.world.query_tag?.(tag, clampedMax) ?? [])];
    results.sort(compareEntityIds);
    return results.slice(0, clampedMax);
  }

  private queryBridgeCtx(): QueryBridgeContext {
    return {
      requireReadWorld: () => this.requireCapability('read_world'),
      consumeFuel: (amount) => this.consumeFuel(amount),
      validateF32: (val, field) => this.validateF32(val, field),
      validateVec2: (v, field) => this.validateVec2(v, field),
      fail: (err) => this.fail(err),
      maxQueryResults: this.limits.max_query_results,
      world: this.world,
    };
  }

  query_raycast(
    origin: ScriptVec2,
    dir: ScriptVec2,
    maxDistance: number,
    tag: string,
    maxResults: number,
  ): ScriptRaycastHit[] {
    return execQueryRaycast(this.queryBridgeCtx(), origin, dir, maxDistance, tag, maxResults);
  }

  query_shapecast(
    origin: ScriptVec2,
    dir: ScriptVec2,
    shape: ScriptCastShape,
    maxDistance: number,
    tag: string,
    maxResults: number,
  ): ScriptShapeCastHit[] {
    return execQueryShapecast(
      this.queryBridgeCtx(),
      origin,
      dir,
      shape,
      maxDistance,
      tag,
      maxResults,
    );
  }

  read_bus_events(kind: string, sinceSeq: number | bigint, maxResults: number): ScriptBusEvent[] {
    return execReadBusEvents(this.queryBridgeCtx(), kind, sinceSeq, maxResults);
  }

  spawn_prefab(prefab: string, pos: ScriptVec2): ScriptEntityId | null {
    this.requireCapability('spawn_prefab');
    this.consumeFuel(4);
    const normPos = this.validateVec2(pos, 'spawn_prefab.pos');
    this.pushIntent({ kind: 'SpawnPrefab', prefab, pos: normPos });
    return null;
  }

  despawn(id: ScriptEntityId): void {
    this.requireCapability('despawn');
    this.consumeFuel(2);
    this.pushIntent({
      kind: 'Despawn',
      entity: { index: id.index >>> 0, gen: id.gen >>> 0 },
    });
  }

  patch_component_json(id: ScriptEntityId, component: string, patchJson: string): void {
    this.requireCapability('mutate_world');
    this.consumeFuel(4);
    this.validateJsonSize(patchJson);
    if (this.patchesEmitted >= this.limits.max_patches_per_tick) {
      this.fail(
        new ScriptHostError(
          'ERR_PATCH_CAP_EXCEEDED',
          `ERR_PATCH_CAP_EXCEEDED: exceeded ${this.limits.max_patches_per_tick} component patches per tick`,
        ),
      );
    }
    if (this.world.component_schema) {
      const schema = this.world.component_schema(component);
      if (!schema) {
        this.fail(
          new ScriptHostError(
            'ERR_INVALID_SCRIPT',
            `component \`${component}\` is not registered`,
            { field: component },
          ),
        );
      }
      if (schema.read_only) {
        this.fail(
          new ScriptHostError(
            'ERR_INVALID_SCRIPT',
            `component \`${component}\` is read-only`,
            { field: component },
          ),
        );
      }
      let parsedPatch: unknown;
      try {
        parsedPatch = JSON.parse(patchJson);
      } catch (e) {
        this.fail(
          new ScriptHostError(
            'ERR_INVALID_SCRIPT',
            `invalid patch JSON for \`${component}\`: ${String(e)}`,
            { field: component },
          ),
        );
      }
      if (parsedPatch === null || typeof parsedPatch !== 'object' || Array.isArray(parsedPatch)) {
        this.fail(
          new ScriptHostError(
            'ERR_INVALID_SCRIPT',
            `patch JSON for \`${component}\` must be an object`,
            { field: component },
          ),
        );
      }
      const patchKeys = Object.keys(parsedPatch as Record<string, unknown>);
      if (schema.allowed_keys) {
        const allowed = new Set(schema.allowed_keys);
        for (const k of patchKeys) {
          if (!allowed.has(k)) {
            this.fail(
              new ScriptHostError(
                'ERR_INVALID_SCRIPT',
                `component \`${component}\` patch contains unknown key \`${k}\``,
                { field: `${component}.${k}` },
              ),
            );
          }
        }
      }
      const encoded = JSON.stringify(canonicalizeJsonValue(parsedPatch));
      this.patchesEmitted += 1;
      this.pushIntent({
        kind: 'PatchComponentJson',
        entity: { index: id.index >>> 0, gen: id.gen >>> 0 },
        component,
        patch_json: encoded,
      });
      return;
    }

    let parsed: unknown;
    try {
      parsed = JSON.parse(patchJson);
    } catch (e) {
      this.fail(
        new ScriptHostError(
          'ERR_INVALID_SCRIPT',
          `invalid patch JSON for \`${component}\`: ${String(e)}`,
          { field: component },
        ),
      );
    }
    const encoded = JSON.stringify(canonicalizeJsonValue(parsed));
    this.patchesEmitted += 1;
    this.pushIntent({
      kind: 'PatchComponentJson',
      entity: { index: id.index >>> 0, gen: id.gen >>> 0 },
      component,
      patch_json: encoded,
    });
  }

  apply_impulse(id: ScriptEntityId, dx: number, dy: number): void {
    this.requireCapability('apply_impulse');
    this.consumeFuel(2);
    const normDx = this.validateF32(dx, 'apply_impulse.dx');
    const normDy = this.validateF32(dy, 'apply_impulse.dy');
    this.pushIntent({
      kind: 'ApplyImpulse',
      entity: { index: id.index >>> 0, gen: id.gen >>> 0 },
      dx: normDx,
      dy: normDy,
    });
  }

  request_level_transition(levelId: string, entrySpawn: string): void {
    this.requireCapability('level_flow');
    this.consumeFuel(4);
    if (!levelId) {
      this.fail(
        new ScriptHostError(
          'ERR_INVALID_SCRIPT',
          'request_level_transition level_id must be non-empty',
          { field: 'request_level_transition.level_id' },
        ),
      );
    }
    this.pushIntent({
      kind: 'RequestLevelTransition',
      level_id: levelId,
      entry_spawn: entrySpawn,
    });
  }

  emit_event(eventKind: string, payloadJson: string): void {
    this.requireCapability('emit_event');
    this.consumeFuel(2);
    this.validateJsonSize(payloadJson);
    if (this.eventsEmitted >= this.limits.max_events_per_tick) {
      this.fail(
        new ScriptHostError(
          'ERR_EVENT_CAP_EXCEEDED',
          `ERR_EVENT_CAP_EXCEEDED: exceeded ${this.limits.max_events_per_tick} events per tick`,
        ),
      );
    }
    this.eventsEmitted += 1;
    this.pushIntent({
      kind: 'EmitEvent',
      event_kind: eventKind,
      payload_json: payloadJson,
    });
  }

  emit_cue(cueId: string, pos: ScriptVec2, intensity: number): void {
    this.requireCapability('emit_cue');
    this.consumeFuel(2);
    if (this.cuesEmitted >= this.limits.max_cues_per_tick) {
      this.fail(
        new ScriptHostError(
          'ERR_CUE_CAP_EXCEEDED',
          `ERR_CUE_CAP_EXCEEDED: exceeded ${this.limits.max_cues_per_tick} cues per tick`,
        ),
      );
    }
    const normPos = this.validateVec2(pos, 'emit_cue.pos');
    const normIntensity = this.validateF32(intensity, 'emit_cue.intensity');
    this.cuesEmitted += 1;
    this.pushIntent({
      kind: 'EmitCueAt',
      cue_id: cueId,
      pos: normPos,
      intensity: normIntensity,
    });
  }

  emit_ui_signal(key: string, valueJson: string): void {
    this.requireCapability('emit_ui_signal');
    this.consumeFuel(2);
    this.validateJsonSize(valueJson);
    if (this.uiSignalsEmitted >= this.limits.max_ui_signals_per_tick) {
      this.fail(
        new ScriptHostError(
          'ERR_UI_SIGNAL_CAP_EXCEEDED',
          `ERR_UI_SIGNAL_CAP_EXCEEDED: exceeded ${this.limits.max_ui_signals_per_tick} ui signals per tick`,
        ),
      );
    }
    let parsed: unknown;
    try {
      parsed = JSON.parse(valueJson);
    } catch (e) {
      this.fail(
        new ScriptHostError(
          'ERR_INVALID_SCRIPT',
          `invalid UI signal JSON for \`${key}\`: ${String(e)}`,
          { field: key },
        ),
      );
    }
    const encoded = JSON.stringify(canonicalizeJsonValue(parsed));
    this.uiSignalsEmitted += 1;
    this.pushIntent({ kind: 'EmitUiSignal', key, value_json: encoded });
  }

  rng_next_u32(stream: number): number {
    this.requireCapability('rng');
    this.consumeFuel(1);
    return (this.world.rng_next_u32?.(stream >>> 0) ?? 0) >>> 0;
  }

  /**
   * Builds the `aetheria_host` import object matching `crates/aetheria-script/src/wasmtime_host.rs`
   * for binding directly into `new WebAssembly.Instance(module, imports)`.
   */
  buildImports(getMemory: () => WebAssembly.Memory | null): WebAssembly.ModuleImports {
    return buildHostImports(this, getMemory, (err) => this.fail(err));
  }

  /**
   * Finalizes the invocation atomically: on `null` error returns canonical sorted intents;
   * on any error discards **all** queued intents and records the canonical violation.
   */
  finish(err: unknown = null): ScriptTickOutput {
    const resolvedErr =
      err === null || err === undefined
        ? null
        : this.firstError ??
          (err instanceof ScriptHostError
            ? err
            : new ScriptHostError('script_trapped', String(err)));

    if (resolvedErr) {
      this.pendingIntents = [];
      const ruleId = ruleIdForError(resolvedErr);
      if (!this.violations.some((v) => v.rule_id === ruleId)) {
        this.recordViolation(ruleId, resolvedErr.message);
      }
      return {
        module_id: this.moduleId,
        ok: false,
        intents: [],
        queued_intents: [],
        violations: this.violations,
        fuel_consumed: this._fuelConsumed,
        error: resolvedErr,
      };
    }

    const sorted = sortCanonicalIntents(this.pendingIntents);
    return {
      module_id: this.moduleId,
      ok: true,
      intents: sorted.map((q) => q.intent),
      queued_intents: sorted,
      violations: this.violations,
      fuel_consumed: this._fuelConsumed,
    };
  }
}
