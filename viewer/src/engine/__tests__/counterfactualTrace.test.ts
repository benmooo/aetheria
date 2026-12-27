import { describe, expect, test } from 'bun:test';
import { createElement } from 'react';
import { renderToStaticMarkup } from 'react-dom/server';
import {
  buildBranchPresetInputs,
  buildLocalPreviewBranchCompare,
  buildLocalPreviewTraceReport,
  CounterfactualTracePanel,
  filterCausalTrace,
  formatEntityRef,
  formatSignedDelta,
  summarizeBranchReport,
} from '../../components/CounterfactualTracePanel';
import { InspectorDock } from '../../components/InspectorDock';
import { DaemonHttpClient } from '../daemonClient';
import type {
  ReplayBranchReport,
  SliceCompareCounterfactualResponse,
  TickTraceReport,
} from '../types';

function makeSampleTraceReport(): TickTraceReport {
  return {
    from_tick: 10,
    to_tick: 12,
    hash_before: 'aaaa111122223333444455556666777788889999aaaabbbbccccddddeeeeffff',
    hash_after: 'bbbb111122223333444455556666777788889999aaaabbbbccccddddeeeeffff',
    events: [
      {
        tick: 12,
        phase: 'CombatAndState',
        kind: 'damage_dealt',
        source_entity: { index: 1, gen: 1 },
        target_entity: { index: 7, gen: 2 },
        seq: 42,
        payload_json: '{"amount_bp":300}',
      },
      {
        tick: 12,
        phase: 'PhysicsStep',
        kind: 'contact_started',
        source_entity: { index: 2, gen: 1 },
        target_entity: null,
        seq: 43,
        payload_json: '{}',
      },
    ],
    physics_events: [],
    entity_deltas: [
      {
        entity_id: { index: 1, gen: 1 },
        change_kind: 'modified',
        changed_components: ['combat.cooldowns', 'core.transform'],
        linked_event_seqs: [42],
      },
      {
        entity_id: { index: 7, gen: 2 },
        change_kind: 'modified',
        changed_components: ['combat.health'],
        linked_event_seqs: [42],
      },
      {
        entity_id: { index: 9, gen: 1 },
        change_kind: 'spawned',
        changed_components: [],
        linked_event_seqs: [],
      },
    ],
    violations: [
      {
        rule_id: 'no_wall_tunneling',
        severity: 'Error',
        tick: 12,
        phase: 'InvariantCheck',
        detail: 'entity e2@1 penetrated wall boundary',
      },
    ],
    omitted_deltas: 1,
    summary: 'tick 10->12: 2 events, 0 physics, 3 entity deltas, 1 violations',
  };
}

function makeSampleBranchResponse(diverged = true): SliceCompareCounterfactualResponse {
  const branch_report: ReplayBranchReport = {
    fork_tick: 12,
    end_tick: 42,
    ticks_compared: 30,
    diverged,
    first_divergence_tick: diverged ? 13 : null,
    baseline_final_hash: '111122223333444455556666777788889999aaaabbbbccccddddeeeeffff0000',
    branch_final_hash: diverged
      ? '999922223333444455556666777788889999aaaabbbbccccddddeeeeffff0000'
      : '111122223333444455556666777788889999aaaabbbbccccddddeeeeffff0000',
    baseline_entity_count: 14,
    branch_entity_count: diverged ? 16 : 14,
    entity_count_delta: diverged ? 2 : 0,
    baseline_event_count: 5,
    branch_event_count: diverged ? 9 : 5,
    event_count_delta: diverged ? 4 : 0,
    metric_deltas: {
      entity_count_delta: diverged ? 2 : 0,
      event_count_delta: diverged ? 4 : 0,
      presentation_cue_delta: diverged ? 3 : 0,
      violation_count_delta: 0,
    },
  };
  return {
    branch_report,
    png_hash_a: 'png_hash_baseline_abc',
    png_hash_b: 'png_hash_branch_xyz',
    metric_deltas: {
      entity_count_delta: branch_report.entity_count_delta,
      event_count_delta: branch_report.event_count_delta,
    },
  };
}

describe('DaemonHttpClient trace & counterfactual branch RPCs', () => {
  test('worldTrace sends world.trace params and unwraps TickTraceReport', async () => {
    const captured: Array<{ method: string; params: Record<string, unknown> }> = [];
    const sampleReport = makeSampleTraceReport();
    const mockFetch = (async (_input: RequestInfo | URL, init?: RequestInit) => {
      const req = JSON.parse(String(init?.body)) as {
        id: number;
        method: string;
        params: Record<string, unknown>;
      };
      captured.push({ method: req.method, params: req.params });
      return new Response(
        JSON.stringify({
          jsonrpc: '2.0',
          id: req.id,
          result: {
            world_id: req.params.world_id,
            report: sampleReport,
          },
        }),
        { status: 200 },
      );
    }) as typeof fetch;

    const client = new DaemonHttpClient('http://127.0.0.1:7420', mockFetch);
    const report = await client.worldTrace('w_0001', 10, 12, 128);

    expect(captured).toEqual([
      {
        method: 'world.trace',
        params: {
          world_id: 'w_0001',
          from_tick: 10,
          to_tick: 12,
          max_entries: 128,
        },
      },
    ]);
    expect(report).toEqual(sampleReport);

    // Omitting optional params only sends world_id.
    await client.worldTrace('w_0002');
    expect(captured[1]).toEqual({
      method: 'world.trace',
      params: { world_id: 'w_0002' },
    });
  });

  test('compareReplayBranches sends slice.compare counterfactual payload and returns ReplayBranchReport', async () => {
    const captured: Array<{ method: string; params: Record<string, unknown> }> = [];
    const sampleResp = makeSampleBranchResponse(true);
    const mockFetch = (async (_input: RequestInfo | URL, init?: RequestInit) => {
      const req = JSON.parse(String(init?.body)) as {
        id: number;
        method: string;
        params: Record<string, unknown>;
      };
      captured.push({ method: req.method, params: req.params });
      return new Response(
        JSON.stringify({
          jsonrpc: '2.0',
          id: req.id,
          result: sampleResp,
        }),
        { status: 200 },
      );
    }) as typeof fetch;

    const client = new DaemonHttpClient('http://127.0.0.1:7420', mockFetch);
    const baselineInputs = [{ player_id: 0, move_x: 0, move_y: 0, aim_x: 32767, aim_y: 0, buttons: 0 }];
    const branchInputs = [{ player_id: 0, move_x: 1, move_y: 0, aim_x: 32767, aim_y: 0, buttons: 1 }];

    const res = await client.compareReplayBranches({
      worldId: 'w_0001',
      forkTick: 12,
      horizonTicks: 30,
      baselineInputs,
      branchInputs,
    });

    expect(captured).toEqual([
      {
        method: 'slice.compare',
        params: {
          world_id: 'w_0001',
          fork_tick: 12,
          horizon_ticks: 30,
          baseline_inputs: baselineInputs,
          branch_inputs: branchInputs,
        },
      },
    ]);
    expect(res.branch_report?.diverged).toBe(true);
    expect(res.branch_report?.first_divergence_tick).toBe(13);
    expect(res.branch_report?.entity_count_delta).toBe(2);
    expect(res.png_hash_a).toBe('png_hash_baseline_abc');
    expect(res.png_hash_b).toBe('png_hash_branch_xyz');
  });
});

describe('CounterfactualTracePanel helpers & rendering', () => {
  test('filterCausalTrace filters entity_deltas and event links by entity, component, or kind', () => {
    const report = makeSampleTraceReport();

    const byEntity = filterCausalTrace(report, 'e7@2');
    expect(byEntity.entityDeltas.map((d) => formatEntityRef(d.entity_id))).toEqual(['e7@2']);
    expect(byEntity.eventLinks.map((e) => e.seq)).toEqual([42]);

    const byComponent = filterCausalTrace(report, 'transform');
    expect(byComponent.entityDeltas.map((d) => formatEntityRef(d.entity_id))).toEqual(['e1@1']);
    expect(byComponent.eventLinks).toEqual([]);

    const byEventKind = filterCausalTrace(report, 'contact_started');
    expect(byEventKind.entityDeltas).toEqual([]);
    expect(byEventKind.eventLinks.map((e) => e.seq)).toEqual([43]);

    const unfiltered = filterCausalTrace(report, '   ');
    expect(unfiltered.entityDeltas.length).toBe(3);
    expect(unfiltered.eventLinks.length).toBe(2);
  });

  test('formatting and offline local preview builders produce valid deterministic payloads', () => {
    expect(formatEntityRef({ index: 4, gen: 1 })).toBe('e4@1');
    expect(formatEntityRef(null)).toBe('—');
    expect(formatSignedDelta(3)).toBe('+3');
    expect(formatSignedDelta(-2)).toBe('-2');
    expect(formatSignedDelta(0)).toBe('0');

    const branchResp = makeSampleBranchResponse(true);
    expect(summarizeBranchReport(branchResp.branch_report!)).toContain('diverged @ tick 13');
    expect(summarizeBranchReport(branchResp.branch_report!)).toContain('Δentities +2');

    const convergedResp = makeSampleBranchResponse(false);
    expect(summarizeBranchReport(convergedResp.branch_report!)).toContain('converged over 30 ticks');

    const preset = buildBranchPresetInputs('neutral_vs_dash', 10);
    expect(preset.baselineInputs.length).toBe(10);
    expect(preset.branchInputs.length).toBe(10);
    expect((preset.branchInputs[0] as { buttons: number }).buttons).toBe(4);

    const previewTrace = buildLocalPreviewTraceReport(25, 'deadbeef00001111', []);
    expect(previewTrace.from_tick).toBe(24);
    expect(previewTrace.to_tick).toBe(25);
    expect(previewTrace.entity_deltas.length).toBeGreaterThan(0);

    const previewBranch = buildLocalPreviewBranchCompare(25, 40, 'deadbeef00001111', true);
    expect(previewBranch.branch_report?.fork_tick).toBe(25);
    expect(previewBranch.branch_report?.end_tick).toBe(65);
    expect(previewBranch.branch_report?.diverged).toBe(true);
  });

  test('renders CounterfactualTracePanel in live daemon and offline preview modes and integrates into InspectorDock', () => {
    const traceReport = makeSampleTraceReport();
    const branchCompare = makeSampleBranchResponse(true);

    const liveHtml = renderToStaticMarkup(
      createElement(CounterfactualTracePanel, {
        daemonMode: true,
        currentTick: 12,
        currentHash: traceReport.hash_after,
        violations: traceReport.violations,
        traceReport,
        traceRunning: false,
        onRunTrace: () => {},
        branchCompare,
        branchRunning: false,
        onRunBranchCompare: () => {},
      }),
    );

    expect(liveHtml).toContain('DAEMON LIVE');
    expect(liveHtml).toContain('ticks 10..12');
    expect(liveHtml).toContain('1 violations');
    expect(liveHtml).toContain('no_wall_tunneling');
    expect(liveHtml).toContain('e1@1');
    expect(liveHtml).toContain('combat.cooldowns');
    expect(liveHtml).toContain('damage_dealt');
    expect(liveHtml).toContain('DIVERGED');
    expect(liveHtml).toContain('first_div=13');
    expect(liveHtml).toContain('Δentities=+2');
    expect(liveHtml).toContain('Δevents=+4');
    expect(liveHtml).toContain('presentation_cue_delta');

    const offlineHtml = renderToStaticMarkup(
      createElement(CounterfactualTracePanel, {
        daemonMode: false,
        currentTick: 0,
        currentHash: '',
        violations: [],
        traceReport: null,
        traceRunning: false,
        onRunTrace: () => {},
        branchCompare: null,
        branchRunning: false,
        onRunBranchCompare: () => {},
      }),
    );
    expect(offlineHtml).toContain('LOCAL PREVIEW');
    expect(offlineHtml).toContain('Run Causal Trace');
    expect(offlineHtml).toContain('Compare Branches');

    const dockHtml = renderToStaticMarkup(
      createElement(InspectorDock, {
        digest: null,
        violations: [],
        reachability: null,
        onRunReachability: () => {},
        benchmark: null,
        benchmarkRunning: false,
        onRunBenchmark: () => {},
        benchmarkSupported: true,
        daemonMode: false,
        sweepReport: null,
        sweepRunning: false,
        onRunSweep: () => {},
        guardrailReport: null,
        guardrailRunning: false,
        onRunGuardrails: () => {},
        worktreeReport: null,
        worktreeRunning: false,
        onAuditWorktree: () => {},
        currentTick: 12,
        currentHash: traceReport.hash_after,
        traceReport,
        traceRunning: false,
        onRunTrace: () => {},
        branchCompare,
        branchRunning: false,
        onRunBranchCompare: () => {},
      }),
    );
    expect(dockHtml).toContain('Causal &amp; Counterfactual');
    expect(dockHtml).toContain('DIV');
  });
});
