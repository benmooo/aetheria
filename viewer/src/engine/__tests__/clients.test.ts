import { describe, expect, test } from 'bun:test';
import { readFileSync } from 'node:fs';
import { resolve } from 'node:path';
import { DaemonHttpClient } from '../daemonClient';
import {
  Buttons,
  CANONICAL_BENCHMARK_HASHES,
  LayerMask,
  parseSeedU64,
} from '../types';
import { AetheriaWasmClient, normalizeKnobsPayload } from '../wasmClient';

const WASM_PATH = resolve(import.meta.dir, '../../../public/aetheria_wasm.wasm');

describe('types & bitflags', () => {
  test('LayerMask matches aetheria-perception bit layout', () => {
    expect(LayerMask.TILES).toBe(1);
    expect(LayerMask.SPRITES).toBe(2);
    expect(LayerMask.HITBOXES).toBe(4);
    expect(LayerMask.HURTBOXES).toBe(8);
    expect(LayerMask.VELOCITIES).toBe(16);
    expect(LayerMask.NAVGRID).toBe(32);
    expect(LayerMask.IDS).toBe(64);
    expect(LayerMask.VIOLATIONS).toBe(128);
    expect(LayerMask.ALL).toBe(255);
    expect(LayerMask.DEFAULT_DEBUG).toBe(255 & ~LayerMask.NAVGRID);
  });

  test('parseSeedU64 splits 64-bit hex seed into lo/hi u32 halves', () => {
    const parsed = parseSeedU64('0xae74e21a00000001');
    expect(parsed.lo).toBe(0x00000001);
    expect(parsed.hi).toBe(0xae74e21a);
    expect(parsed.hex).toBe('0xae74e21a00000001');
  });
});

describe('DaemonHttpClient JSON-RPC 2.0 framing', () => {
  test('dispatches health, world.load, world.step, and perceive.frame with layer_mask + png_base64', async () => {
    const calls: Array<{ url: string; method: string; body?: Record<string, unknown> }> = [];
    const mockFetch = (async (input: RequestInfo | URL, init?: RequestInit) => {
      const url = String(input);
      const method = init?.method ?? 'GET';
      const body = init?.body ? (JSON.parse(String(init.body)) as Record<string, unknown>) : undefined;
      calls.push({ url, method, body });

      if (url.endsWith('/health')) {
        return new Response(JSON.stringify({ ok: true, sessions: 1 }), { status: 200 });
      }
      const rpcMethod = body?.method;
      if (rpcMethod === 'world.load') {
        return new Response(
          JSON.stringify({
            jsonrpc: '2.0',
            id: body?.id,
            result: {
              world_id: 'w_0001',
              level_id: 'floor_01_hub',
              tick: 0,
              hash: 'abc',
              spec_hash: 'def',
              entity_count: 10,
            },
          }),
          { status: 200 },
        );
      }
      if (rpcMethod === 'perceive.frame') {
        return new Response(
          JSON.stringify({
            jsonrpc: '2.0',
            id: body?.id,
            result: {
              width: 320,
              height: 240,
              png_base64: 'iVBORw0KGgo=',
            },
          }),
          { status: 200 },
        );
      }
      return new Response(
        JSON.stringify({
          jsonrpc: '2.0',
          id: body?.id,
          result: { tick: 5, hash: 'fed', entity_count: 10, violations: [] },
        }),
        { status: 200 },
      );
    }) as typeof fetch;

    const client = new DaemonHttpClient('http://127.0.0.1:7420', mockFetch);
    const health = await client.health();
    expect(health.ok).toBe(true);

    const loaded = await client.loadWorld('floor_01_hub');
    expect(loaded.world_id).toBe('w_0001');

    const step = await client.step('w_0001', 5, [
      { player_id: 0, move_x: 1, move_y: 0, aim_x: 32767, aim_y: 0, buttons: Buttons.PRIMARY },
    ]);
    expect(step.tick).toBe(5);

    const frame = await client.frame('w_0001', 320, 240, LayerMask.DEFAULT_DEBUG);
    expect(frame.png_base64).toBe('iVBORw0KGgo=');

    const frameCall = calls.find((c) => c.body?.method === 'perceive.frame');
    expect((frameCall?.body?.params as Record<string, unknown>)?.layer_mask).toBe(
      LayerMask.DEFAULT_DEBUG,
    );
    expect((frameCall?.body?.params as Record<string, unknown>)?.include_png_base64).toBe(true);
  });

  test('dispatches Horizon 2 Scale QA RPCs (runSweep, runGuardrails, auditWorktree)', async () => {
    const methods: string[] = [];
    const mockFetch = (async (_input: RequestInfo | URL, init?: RequestInit) => {
      const body = JSON.parse(String(init?.body)) as {
        id: number;
        method: string;
        params: Record<string, unknown>;
      };
      methods.push(body.method);
      if (body.method === 'verify.sweep') {
        return new Response(
          JSON.stringify({
            jsonrpc: '2.0',
            id: body.id,
            result: {
              report: {
                level_id: 'floor_01_hub',
                base_seed: 1,
                total_variants: 2,
                total_sessions: 4,
                variants: [
                  {
                    variant: { variant_id: 'v0', label: 'damage=1200' },
                    metrics: {
                      win_rate: 0.75,
                      mean_clear_ticks: 90,
                      mean_damage_taken_bp: 500,
                      violation_rate: 0,
                      unbeatable_seeds: 0,
                      objective_score: 0.92,
                    },
                    pareto_rank: 0,
                  },
                ],
                recommendations: ['Prefer v0'],
              },
            },
          }),
          { status: 200 },
        );
      }
      if (body.method === 'spec.guardrails') {
        return new Response(
          JSON.stringify({
            jsonrpc: '2.0',
            id: body.id,
            result: {
              passed: true,
              diagnostics: [],
              auto_colliders: { hero_idle: { vertex_count: 4 } },
              total_asset_bytes: 128,
            },
          }),
          { status: 200 },
        );
      }
      return new Response(
        JSON.stringify({
          jsonrpc: '2.0',
          id: body.id,
          result: {
            report: {
              role: body.params.role,
              passed: false,
              allowed_files: [],
              forbidden_violations: ['crates/aetheria-ecs/src/schema.rs'],
              escalations: ['crates/aetheria-ecs/src/schema.rs'],
              required_gates: ['determinism-10k'],
            },
          },
        }),
        { status: 200 },
      );
    }) as typeof fetch;

    const client = new DaemonHttpClient('http://127.0.0.1:7420', mockFetch);

    const sweep = await client.runSweep({
      level_id: 'floor_01_hub',
      seeds_per_variant: 2,
      axes: [{ target: 'weapon.pulse_carbine', field: 'damage_bp', values: [900, 1200] }],
    });
    expect(sweep.report.variants[0].pareto_rank).toBe(0);
    expect(sweep.report.total_variants).toBe(2);

    const guard = await client.runGuardrails({ world_id: 'w_0001', check_orphans: true });
    expect(guard.passed).toBe(true);
    expect(guard.total_asset_bytes).toBe(128);

    const audit = await client.auditWorktree('level_design', [
      'crates/aetheria-ecs/src/schema.rs',
    ]);
    expect(audit.report.passed).toBe(false);
    expect(audit.report.escalations).toEqual(['crates/aetheria-ecs/src/schema.rs']);
    expect(methods).toEqual(['verify.sweep', 'spec.guardrails', 'studio.audit_worktree']);
  });
});

describe('AetheriaWasmClient real WASM integration', () => {
  test('loads, steps, renders RGBA, rewinds, patches knobs, verifies reachability, and exports replay', async () => {
    const wasmBytes = readFileSync(WASM_PATH);
    const client = await AetheriaWasmClient.loadFromBytes(wasmBytes);

    const hA = client.createWorld('floor_01_hub', 1, 0xae74e21a, 5);
    const hB = client.createWorld('floor_01_hub', 1, 0xae74e21a, 5);

    const knobsRaw = client.getKnobsRaw(hB);
    const knobs = normalizeKnobsPayload(knobsRaw);
    expect(knobs.length).toBeGreaterThan(0);

    const step1 = client.step(hA, 1, 0, 32767, 0, Buttons.PRIMARY, 10);
    expect(step1.tick).toBe(10);
    expect(step1.hash.length).toBe(64);

    const rgba = client.renderRgba(hA, 64, 48, LayerMask.DEFAULT_DEBUG);
    expect(rgba.byteLength).toBe(64 * 48 * 4);

    const digest = client.getDigest(hA, 600);
    expect(digest.tick).toBe(10);

    const rew = client.rewind(hA, 5);
    expect(rew.tick).toBe(5);
    expect(rew.hash.length).toBe(64);

    const reach = client.verifyReachability(hA);
    expect(typeof reach.reachable).toBe('boolean');

    const replayJson = client.exportReplay(hA);
    const replay = JSON.parse(replayJson) as { seed: number; tick_hz: number };
    expect(replay.tick_hz).toBe(60);

    // Knob patch diverges Variant B from baseline Variant A.
    const patched = client.patchKnob(hB, {
      weapon_id: 'pulse_carbine',
      damage_bp: 3000,
      cooldown_ticks: 6,
    });
    expect(patched.spec_hash).toBeDefined();

    const sA = client.step(hA, 1, 0, 32767, 0, Buttons.PRIMARY, 12);
    const sB = client.step(hB, 1, 0, 32767, 0, Buttons.PRIMARY, 12);
    expect(sB.hash).not.toBe(sA.hash);

    client.destroyWorld(hA);
    client.destroyWorld(hB);
  });

  test('10,000-tick WASM benchmark matches all 11 canonical macOS ARM64 hashes', async () => {
    const wasmBytes = readFileSync(WASM_PATH);
    const client = await AetheriaWasmClient.loadFromBytes(wasmBytes);

    const result = client.runBenchmark(10_000);
    expect(result.ticks).toBe(10_000);
    expect(result.violations_count).toBe(0);
    expect(result.checkpoints.length).toBe(CANONICAL_BENCHMARK_HASHES.length);
    for (let i = 0; i < CANONICAL_BENCHMARK_HASHES.length; i++) {
      expect(result.checkpoints[i]).toEqual(CANONICAL_BENCHMARK_HASHES[i]);
    }
  }, 30_000);
});
