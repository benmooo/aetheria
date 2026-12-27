/** JSON-RPC 2.0 HTTP client targeting the local `aetheriad` daemon (`http://127.0.0.1:7420`). */

import type {
  ReachabilityReport,
  RewindResult,
  SemanticDigest,
  SliceCompareCounterfactualResponse,
  StepResult,
  TickTraceReport,
} from './types';

export interface DaemonHealth {
  ok: boolean;
  sessions: number;
}

export interface DaemonWorldLoadResult {
  world_id: string;
  level_id: string;
  tick: number;
  hash: string;
  spec_hash: string;
  entity_count: number;
}

export interface DaemonFrameResult {
  width: number;
  height: number;
  png_bytes?: number;
  png_base64?: string;
  command_count?: number;
  [key: string]: unknown;
}

export type StudioRole = 'systems' | 'level_design' | 'balance' | 'qa';

export interface GuardrailParams {
  world_id?: string;
  asset_bytes_b64?: Record<string, string>;
  alpha_threshold?: number;
  max_palette_distance_sq?: number;
  check_orphans?: boolean;
}

export interface GuardrailReport {
  passed: boolean;
  diagnostics: Array<{
    file: string;
    line: number;
    column: number;
    rule_id: string;
    severity: string;
    message: string;
    fix_hint: string;
  }>;
  auto_colliders: Record<string, unknown>;
  total_asset_bytes: number;
}

export interface SweepAxis {
  target: string;
  field: string;
  values: number[];
}

export interface SweepParams {
  level_id?: string;
  base_seed?: number;
  seeds_per_variant?: number;
  max_ticks?: number;
  bot_class?: 'Search' | 'Fuzz' | 'Scripted';
  target_win_rate_min?: number;
  target_win_rate_max?: number;
  thread_count?: number;
  axes?: SweepAxis[];
}

export interface SweepVariantMetrics {
  win_rate: number;
  mean_clear_ticks: number;
  mean_damage_taken_bp: number;
  violation_rate: number;
  unbeatable_seeds: number;
  objective_score: number;
}

export interface SweepVariantResult {
  variant: {
    variant_id?: string;
    label?: string;
    settings?: Array<{ target: string; field: string; value: number }>;
    [key: string]: unknown;
  };
  metrics: SweepVariantMetrics;
  sessions?: unknown[];
  pareto_rank: number;
}

export interface SweepReport {
  level_id: string;
  base_seed: number;
  total_variants: number;
  total_sessions: number;
  variants: SweepVariantResult[];
  recommendations: string[];
}

export interface FarmShardParams {
  job_id?: string;
  shard_id: number;
  total_shards: number;
  level_id?: string;
  base_seed?: number;
  total_sessions?: number;
  max_ticks?: number;
  bot_class?: 'Fuzz' | 'Search' | 'Scripted';
  thread_count?: number;
}

export interface FarmShardResult {
  shard_hash: string;
  [key: string]: unknown;
}

export interface PlaytestReport {
  [key: string]: unknown;
}

export interface WorktreeAuditReport {
  role: StudioRole | string;
  passed: boolean;
  allowed_files: string[];
  forbidden_violations: string[];
  escalations: string[];
  required_gates: string[];
}

export interface JsonRpcEnvelope<T> {
  jsonrpc: '2.0';
  id: number | string | null;
  result?: T;
  error?: {
    code: number;
    message: string;
    data?: unknown;
  };
}

export class DaemonHttpClient {
  private nextId = 1;
  private readonly baseUrl: string;
  private readonly fetchImpl: typeof fetch;

  constructor(baseUrl = 'http://127.0.0.1:7420', fetchImpl: typeof fetch = fetch) {
    this.baseUrl = baseUrl.replace(/\/+$/, '');
    this.fetchImpl = fetchImpl;
  }

  getBaseUrl(): string {
    return this.baseUrl;
  }

  async health(): Promise<DaemonHealth> {
    const res = await this.fetchImpl(`${this.baseUrl}/health`, { method: 'GET' });
    if (!res.ok) {
      throw new Error(`Daemon /health HTTP ${res.status}`);
    }
    return (await res.json()) as DaemonHealth;
  }

  async call<T>(method: string, params: Record<string, unknown> = {}): Promise<T> {
    const id = this.nextId++;
    const body = JSON.stringify({
      jsonrpc: '2.0',
      id,
      method,
      params,
    });
    const res = await this.fetchImpl(`${this.baseUrl}/rpc`, {
      method: 'POST',
      headers: { 'Content-Type': 'application/json' },
      body,
    });
    if (!res.ok) {
      throw new Error(`Daemon RPC HTTP ${res.status} for ${method}`);
    }
    const envelope = (await res.json()) as JsonRpcEnvelope<T>;
    if (envelope.error) {
      throw new Error(`RPC ${method} error (${envelope.error.code}): ${envelope.error.message}`);
    }
    return envelope.result as T;
  }

  loadWorld(
    levelId = 'floor_01_hub',
    seed = 0xae74e21a00000001n,
    checkpointEvery = 60,
  ): Promise<DaemonWorldLoadResult> {
    return this.call<DaemonWorldLoadResult>('world.load', {
      project_path: 'embedded://blueprint',
      level_id: levelId,
      seed: Number(seed & 0x1fffffffffffffn),
      checkpoint_every: checkpointEvery,
    });
  }

  step(
    worldId: string,
    ticks = 1,
    inputs: Array<{
      player_id: number;
      move_x: number;
      move_y: number;
      aim_x: number;
      aim_y: number;
      buttons: number;
    }> = [],
  ): Promise<StepResult> {
    return this.call<StepResult>('world.step', {
      world_id: worldId,
      ticks,
      inputs,
    });
  }

  rewind(worldId: string, targetTick: number): Promise<RewindResult> {
    return this.call<RewindResult>('world.rewind', {
      world_id: worldId,
      target_tick: targetTick,
    });
  }

  digest(worldId: string, maxTokens = 600): Promise<{ digest: SemanticDigest }> {
    return this.call<{ digest: SemanticDigest }>('perceive.digest', {
      world_id: worldId,
      max_tokens: maxTokens,
    });
  }

  frame(
    worldId: string,
    width: number,
    height: number,
    layerMask: number,
  ): Promise<DaemonFrameResult> {
    return this.call<DaemonFrameResult>('perceive.frame', {
      world_id: worldId,
      width,
      height,
      layer_mask: layerMask,
      include_png_base64: true,
    });
  }

  reachability(worldId: string, levelId?: string): Promise<{ report: ReachabilityReport }> {
    return this.call<{ report: ReachabilityReport }>('verify.reachability', {
      world_id: worldId,
      ...(levelId ? { level_id: levelId } : {}),
    });
  }

  queryEntities(worldId: string, limit = 50): Promise<unknown> {
    return this.call<unknown>('entity.query', {
      world_id: worldId,
      page: { limit },
    });
  }

  exportReplay(worldId: string): Promise<{ replay: unknown }> {
    return this.call<{ replay: unknown }>('replay.record', {
      world_id: worldId,
    });
  }

  runGuardrails(params: GuardrailParams = {}): Promise<GuardrailReport> {
    return this.call<GuardrailReport>('spec.guardrails', { ...params });
  }

  runSweep(params: SweepParams = {}): Promise<{ report: SweepReport }> {
    return this.call<{ report: SweepReport }>('verify.sweep', { ...params });
  }

  runFarmShard(params: FarmShardParams): Promise<{ shard: FarmShardResult }> {
    return this.call<{ shard: FarmShardResult }>('verify.farm_shard', { ...params });
  }

  mergeFarmShards(shards: FarmShardResult[]): Promise<{ report: PlaytestReport }> {
    return this.call<{ report: PlaytestReport }>('verify.farm_merge', { shards });
  }

  auditWorktree(
    role: StudioRole,
    changedFiles: string[],
  ): Promise<{ report: WorktreeAuditReport }> {
    return this.call<{ report: WorktreeAuditReport }>('studio.audit_worktree', {
      role,
      changed_files: changedFiles,
    });
  }

  async worldTrace(
    worldId: string,
    fromTick?: number,
    toTick?: number,
    maxEntities?: number,
  ): Promise<TickTraceReport> {
    const params: Record<string, unknown> = { world_id: worldId };
    if (fromTick !== undefined) params.from_tick = fromTick;
    if (toTick !== undefined) params.to_tick = toTick;
    if (maxEntities !== undefined) params.max_entries = maxEntities;

    const res = await this.call<{ world_id: string; report: TickTraceReport } | TickTraceReport>(
      'world.trace',
      params,
    );
    return 'report' in res ? res.report : res;
  }

  compareReplayBranches(params: {
    worldId: string;
    forkTick?: number;
    horizonTicks?: number;
    baselineInputs?: unknown[];
    branchInputs?: unknown[];
  }): Promise<SliceCompareCounterfactualResponse> {
    const rpcParams: Record<string, unknown> = {
      world_id: params.worldId,
    };
    if (params.forkTick !== undefined) rpcParams.fork_tick = params.forkTick;
    if (params.horizonTicks !== undefined) rpcParams.horizon_ticks = params.horizonTicks;
    if (params.baselineInputs !== undefined) rpcParams.baseline_inputs = params.baselineInputs;
    if (params.branchInputs !== undefined) rpcParams.branch_inputs = params.branchInputs;

    return this.call<SliceCompareCounterfactualResponse>('slice.compare', rpcParams);
  }
}
