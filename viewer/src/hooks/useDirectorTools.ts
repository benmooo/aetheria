import { useCallback, useState, type Dispatch, type MutableRefObject, type SetStateAction } from 'react';
import { type VariantViewState } from '../components/ABCompareView';
import {
  buildLocalPreviewBranchCompare,
  buildLocalPreviewTraceReport,
  type BranchCompareRequest,
} from '../components/CounterfactualTracePanel';
import {
  type DaemonHttpClient,
  type GuardrailReport,
  type StudioRole,
  type SweepReport,
  type WorktreeAuditReport,
} from '../engine/daemonClient';
import {
  type BenchmarkResult,
  type ConsoleMode,
  type KnobDescriptor,
  type LevelId,
  type ReachabilityReport,
  type SliceCompareCounterfactualResponse,
  type TickTraceReport,
  type ViolationRecord,
} from '../engine/types';
import { type AetheriaWasmClient } from '../engine/wasmClient';

function downloadJson(filename: string, text: string): void {
  const blob = new Blob([text], { type: 'application/json' });
  const url = URL.createObjectURL(blob);
  const a = document.createElement('a');
  a.href = url;
  a.download = filename;
  a.click();
  URL.revokeObjectURL(url);
}

export interface UseDirectorToolsParams {
  mode: ConsoleMode;
  levelId: LevelId;
  tick: number;
  stateHash: string;
  violations: ViolationRecord[];
  knobs: KnobDescriptor[];
  setKnobs: Dispatch<SetStateAction<KnobDescriptor[]>>;
  setStateHash: Dispatch<SetStateAction<string>>;
  setVariantB: Dispatch<SetStateAction<VariantViewState>>;
  setLastPatchSummary: Dispatch<SetStateAction<string>>;
  setError: Dispatch<SetStateAction<string | null>>;
  wasmRef: MutableRefObject<AetheriaWasmClient | null>;
  handleRef: MutableRefObject<number>;
  handleBRef: MutableRefObject<number>;
  daemonRef: MutableRefObject<DaemonHttpClient>;
  daemonWorldRef: MutableRefObject<string | null>;
}

export function useDirectorTools({
  mode,
  levelId,
  tick,
  stateHash,
  violations,
  knobs,
  setKnobs,
  setStateHash,
  setVariantB,
  setLastPatchSummary,
  setError,
  wasmRef,
  handleRef,
  handleBRef,
  daemonRef,
  daemonWorldRef,
}: UseDirectorToolsParams) {
  const [reachability, setReachability] = useState<ReachabilityReport | null>(null);
  const [benchmark, setBenchmark] = useState<BenchmarkResult | null>(null);
  const [benchmarkRunning, setBenchmarkRunning] = useState(false);
  const [sweepReport, setSweepReport] = useState<SweepReport | null>(null);
  const [sweepRunning, setSweepRunning] = useState(false);
  const [guardrailReport, setGuardrailReport] = useState<GuardrailReport | null>(null);
  const [guardrailRunning, setGuardrailRunning] = useState(false);
  const [worktreeReport, setWorktreeReport] = useState<WorktreeAuditReport | null>(null);
  const [worktreeRunning, setWorktreeRunning] = useState(false);
  const [traceReport, setTraceReport] = useState<TickTraceReport | null>(null);
  const [traceRunning, setTraceRunning] = useState(false);
  const [branchCompare, setBranchCompare] = useState<SliceCompareCounterfactualResponse | null>(
    null,
  );
  const [branchRunning, setBranchRunning] = useState(false);

  const resetReachability = useCallback(() => {
    setReachability(null);
    setTraceReport(null);
    setBranchCompare(null);
  }, []);

  const handlePatchKnob = useCallback(
    (knob: KnobDescriptor, nextValue: number) => {
      const client = wasmRef.current;
      const targetHandle = mode === 'compare' ? handleBRef.current : handleRef.current;
      if (!client || !targetHandle) return;
      try {
        const patch: Record<string, unknown> =
          knob.scope === 'weapon'
            ? { weapon_id: knob.id, [knob.field]: nextValue }
            : knob.scope === 'enemy'
              ? { enemy_id: knob.id, [knob.field]: nextValue }
              : { [knob.field]: nextValue };
        const res = client.patchKnob(targetHandle, patch);
        setKnobs((prev) =>
          prev.map((k) =>
            k.scope === knob.scope && k.id === knob.id && k.field === knob.field
              ? { ...k, value: nextValue }
              : k,
          ),
        );
        if (typeof res.state_hash === 'string') {
          setStateHash(res.state_hash);
          if (mode === 'compare') {
            setVariantB((prev) => ({ ...prev, hash: res.state_hash as string }));
          }
        }
        setLastPatchSummary(
          `Variant B tuned ${knob.scope}.${knob.id}.${knob.field}: ${knob.baseline ?? knob.value} → ${nextValue}`,
        );
      } catch (err) {
        setError(err instanceof Error ? err.message : String(err));
      }
    },
    [mode, wasmRef, handleBRef, handleRef, setKnobs, setStateHash, setVariantB, setLastPatchSummary, setError],
  );

  const handleResetKnobs = useCallback(() => {
    for (const k of knobs) {
      if (k.baseline !== undefined && k.value !== k.baseline) {
        handlePatchKnob(k, k.baseline);
      }
    }
    setLastPatchSummary('Reset all Variant B knobs back to baseline.');
  }, [knobs, handlePatchKnob, setLastPatchSummary]);

  const handleRunReachability = useCallback(async () => {
    try {
      if (mode === 'daemon' && daemonWorldRef.current) {
        const res = await daemonRef.current.reachability(daemonWorldRef.current, levelId);
        setReachability(res.report);
      } else if (wasmRef.current) {
        const h = mode === 'compare' ? handleBRef.current : handleRef.current;
        if (h) setReachability(wasmRef.current.verifyReachability(h));
      }
    } catch (err) {
      setError(err instanceof Error ? err.message : String(err));
    }
  }, [mode, levelId, daemonRef, daemonWorldRef, wasmRef, handleBRef, handleRef, setError]);

  const handleRunBenchmark = useCallback(() => {
    const client = wasmRef.current;
    if (!client) return;
    setBenchmarkRunning(true);
    window.setTimeout(() => {
      try {
        setBenchmark(client.runBenchmark(10_000));
      } catch (err) {
        setError(err instanceof Error ? err.message : String(err));
      } finally {
        setBenchmarkRunning(false);
      }
    }, 16);
  }, [wasmRef, setError]);

  const handleRunSweep = useCallback(
    async (seedsPerVariant: number) => {
      if (mode !== 'daemon') return;
      setSweepRunning(true);
      setError(null);
      try {
        const res = await daemonRef.current.runSweep({
          level_id: levelId,
          seeds_per_variant: seedsPerVariant,
          max_ticks: 120,
          bot_class: 'Search',
          axes: [
            { target: 'weapon.pulse_carbine', field: 'damage_bp', values: [900, 1200, 1800] },
            { target: 'weapon.pulse_carbine', field: 'cooldown_ticks', values: [12, 24] },
          ],
        });
        setSweepReport(res.report);
      } catch (err) {
        setError(err instanceof Error ? err.message : String(err));
      } finally {
        setSweepRunning(false);
      }
    },
    [mode, levelId, daemonRef, setError],
  );

  const handleRunGuardrails = useCallback(async () => {
    if (mode !== 'daemon') return;
    setGuardrailRunning(true);
    setError(null);
    try {
      const res = await daemonRef.current.runGuardrails({
        ...(daemonWorldRef.current ? { world_id: daemonWorldRef.current } : {}),
        check_orphans: true,
      });
      setGuardrailReport(res);
    } catch (err) {
      setError(err instanceof Error ? err.message : String(err));
    } finally {
      setGuardrailRunning(false);
    }
  }, [mode, daemonRef, daemonWorldRef, setError]);

  const handleAuditWorktree = useCallback(
    async (role: StudioRole, files: string[]) => {
      if (mode !== 'daemon') return;
      setWorktreeRunning(true);
      setError(null);
      try {
        const res = await daemonRef.current.auditWorktree(role, files);
        setWorktreeReport(res.report);
      } catch (err) {
        setError(err instanceof Error ? err.message : String(err));
      } finally {
        setWorktreeRunning(false);
      }
    },
    [mode, daemonRef, setError],
  );

  const handleExportReplay = useCallback(async () => {
    try {
      if (mode === 'daemon' && daemonWorldRef.current) {
        const res = await daemonRef.current.exportReplay(daemonWorldRef.current);
        downloadJson(`${levelId}-t${tick}.replay.json`, JSON.stringify(res.replay, null, 2));
      } else if (wasmRef.current) {
        const h = mode === 'compare' ? handleBRef.current : handleRef.current;
        if (h) {
          const json = wasmRef.current.exportReplay(h);
          downloadJson(`${levelId}-t${tick}.replay.json`, json);
        }
      }
    } catch (err) {
      setError(err instanceof Error ? err.message : String(err));
    }
  }, [mode, levelId, tick, daemonRef, daemonWorldRef, wasmRef, handleBRef, handleRef, setError]);

  const handleRunTrace = useCallback(
    async (fromTick?: number, toTick?: number, maxEntities?: number) => {
      setTraceRunning(true);
      setError(null);
      try {
        if (mode === 'daemon' && daemonWorldRef.current) {
          const report = await daemonRef.current.worldTrace(
            daemonWorldRef.current,
            fromTick,
            toTick,
            maxEntities,
          );
          setTraceReport(report);
        } else {
          const preview = buildLocalPreviewTraceReport(
            toTick ?? tick,
            stateHash,
            violations,
          );
          if (fromTick !== undefined) {
            preview.from_tick = Math.max(0, Math.min(preview.to_tick, fromTick));
          }
          setTraceReport(preview);
        }
      } catch (err) {
        setError(err instanceof Error ? err.message : String(err));
      } finally {
        setTraceRunning(false);
      }
    },
    [mode, tick, stateHash, violations, daemonRef, daemonWorldRef, setError],
  );

  const handleRunBranchCompare = useCallback(
    async (params: BranchCompareRequest) => {
      setBranchRunning(true);
      setError(null);
      try {
        if (mode === 'daemon' && daemonWorldRef.current) {
          const res = await daemonRef.current.compareReplayBranches({
            worldId: daemonWorldRef.current,
            forkTick: params.forkTick,
            horizonTicks: params.horizonTicks,
            baselineInputs: params.baselineInputs,
            branchInputs: params.branchInputs,
          });
          setBranchCompare(res);
        } else {
          const diverge =
            JSON.stringify(params.baselineInputs ?? []) !==
            JSON.stringify(params.branchInputs ?? []);
          setBranchCompare(
            buildLocalPreviewBranchCompare(
              params.forkTick ?? tick,
              params.horizonTicks ?? 30,
              stateHash,
              diverge,
            ),
          );
        }
      } catch (err) {
        setError(err instanceof Error ? err.message : String(err));
      } finally {
        setBranchRunning(false);
      }
    },
    [mode, tick, stateHash, daemonRef, daemonWorldRef, setError],
  );

  return {
    reachability,
    resetReachability,
    benchmark,
    benchmarkRunning,
    sweepReport,
    sweepRunning,
    guardrailReport,
    guardrailRunning,
    worktreeReport,
    worktreeRunning,
    traceReport,
    traceRunning,
    branchCompare,
    branchRunning,
    handlePatchKnob,
    handleResetKnobs,
    handleRunReachability,
    handleRunBenchmark,
    handleRunSweep,
    handleRunGuardrails,
    handleAuditWorktree,
    handleRunTrace,
    handleRunBranchCompare,
    handleExportReplay,
  };
}
