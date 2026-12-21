/** JSON-RPC 2.0 HTTP client targeting the local `aetheriad` daemon (`http://127.0.0.1:7420`). */

import type { ReachabilityReport, RewindResult, SemanticDigest, StepResult } from './types';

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
}
