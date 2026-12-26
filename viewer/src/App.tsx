import { useCallback, useEffect, useRef, useState } from 'react';
import { ABCompareView, type VariantViewState } from './components/ABCompareView';
import { InspectorDock } from './components/InspectorDock';
import { KnobDrawer } from './components/KnobDrawer';
import { OverlayControls } from './components/OverlayControls';
import { TimelineScrubber } from './components/TimelineScrubber';
import { TopBar } from './components/TopBar';
import { ViewportCanvas } from './components/ViewportCanvas';
import { AudioCueSynth } from './engine/audioCues';
import {
  DaemonHttpClient,
  type GuardrailReport,
  type StudioRole,
  type SweepReport,
  type WorktreeAuditReport,
} from './engine/daemonClient';
import {
  type PresenterBackend,
  type PresenterPreference,
  type RenderScene,
} from './engine/presenter';
import { SaveStore } from './engine/saveStore';
import {
  Buttons,
  DEFAULT_BENCHMARK_SEED,
  LayerMask,
  parseSeedU64,
  type BenchmarkResult,
  type ConsoleMode,
  type InputSnapshot,
  type KnobDescriptor,
  type LevelId,
  type ReachabilityReport,
  type SemanticDigest,
  type ViolationRecord,
} from './engine/types';
import { AetheriaWasmClient } from './engine/wasmClient';

const RENDER_W = 480;
const RENDER_H = 320;
const AB_W = 360;
const AB_H = 240;

const emptyVariant = (label: string): VariantViewState => ({
  label,
  rgba: null,
  tick: 0,
  hash: '',
  hpBp: 0,
  maxHpBp: 0,
  entityCount: 0,
  violationCount: 0,
});

function downloadJson(filename: string, text: string): void {
  const blob = new Blob([text], { type: 'application/json' });
  const url = URL.createObjectURL(blob);
  const a = document.createElement('a');
  a.href = url;
  a.download = filename;
  a.click();
  URL.revokeObjectURL(url);
}

export function App() {
  const saveStoreRef = useRef<SaveStore>(new SaveStore());
  const initialSave = saveStoreRef.current.load();

  const [mode, setMode] = useState<ConsoleMode>('wasm');
  const [levelId, setLevelId] = useState<LevelId>('floor_01_hub');
  const [seedInput, setSeedInput] = useState(DEFAULT_BENCHMARK_SEED);
  const [layerMask, setLayerMask] = useState<number>(LayerMask.DEFAULT_DEBUG);
  const [playing, setPlaying] = useState(false);
  const [muted, setMuted] = useState(initialSave.settings.muted);
  const [presenterPreference, setPresenterPreference] = useState<PresenterPreference>(
    initialSave.settings.presenter_preference,
  );
  const [activeBackend, setActiveBackend] = useState<PresenterBackend>('cpu');
  const [activeBackendBadge, setActiveBackendBadge] = useState<string>('Tier-1 CPU');
  const [error, setError] = useState<string | null>(null);
  const [fps, setFps] = useState(0);

  const [ready, setReady] = useState(false);
  const [tick, setTick] = useState(0);
  const [maxTick, setMaxTick] = useState(0);
  const [stateHash, setStateHash] = useState('');
  const [checkpoints, setCheckpoints] = useState<number[]>([]);
  const [violations, setViolations] = useState<ViolationRecord[]>([]);
  const [rgba, setRgba] = useState<Uint8Array | null>(null);
  const [renderScene, setRenderScene] = useState<RenderScene | null>(null);
  const [pngBase64, setPngBase64] = useState<string | null>(null);
  const [shakeAmp, setShakeAmp] = useState(0);
  const [digest, setDigest] = useState<SemanticDigest | null>(null);
  const [reachability, setReachability] = useState<ReachabilityReport | null>(null);
  const [benchmark, setBenchmark] = useState<BenchmarkResult | null>(null);
  const [benchmarkRunning, setBenchmarkRunning] = useState(false);
  const [sweepReport, setSweepReport] = useState<SweepReport | null>(null);
  const [sweepRunning, setSweepRunning] = useState(false);
  const [guardrailReport, setGuardrailReport] = useState<GuardrailReport | null>(null);
  const [guardrailRunning, setGuardrailRunning] = useState(false);
  const [worktreeReport, setWorktreeReport] = useState<WorktreeAuditReport | null>(null);
  const [worktreeRunning, setWorktreeRunning] = useState(false);
  const [knobs, setKnobs] = useState<KnobDescriptor[]>([]);
  const [daemonHealthy, setDaemonHealthy] = useState<boolean | null>(null);

  const [variantA, setVariantA] = useState<VariantViewState>(emptyVariant('Variant A · Baseline'));
  const [variantB, setVariantB] = useState<VariantViewState>(emptyVariant('Variant B · Tuned'));
  const [lastPatchSummary, setLastPatchSummary] = useState(
    'Adjust any knob in the right drawer to compare Variant B against Variant A.',
  );

  const wasmRef = useRef<AetheriaWasmClient | null>(null);
  const handleRef = useRef<number>(0);
  const handleARef = useRef<number>(0);
  const handleBRef = useRef<number>(0);
  const daemonRef = useRef<DaemonHttpClient>(new DaemonHttpClient());
  const daemonWorldRef = useRef<string | null>(null);
  const audioRef = useRef<AudioCueSynth>(new AudioCueSynth());
  const inputRef = useRef<InputSnapshot>({
    moveX: 0,
    moveY: 0,
    aimX: 32767,
    aimY: 0,
    buttons: 0,
  });
  const keysRef = useRef<Set<string>>(new Set());
  const shakeRef = useRef<number>(0);
  const fpsCounterRef = useRef<{ frames: number; lastTs: number }>({
    frames: 0,
    lastTs: performance.now(),
  });

  useEffect(() => {
    const s = saveStoreRef.current.load().settings;
    audioRef.current.setBusGain('master', s.master_gain);
    audioRef.current.setBusGain('bgm', s.bgm_gain);
    audioRef.current.setBusGain('sfx', s.sfx_gain);
    audioRef.current.setBusGain('ui', s.ui_gain);
  }, []);

  useEffect(() => {
    audioRef.current.setMuted(muted);
    saveStoreRef.current.updateSettings({ muted });
  }, [muted]);

  useEffect(() => {
    saveStoreRef.current.updateSettings({ presenter_preference: presenterPreference });
  }, [presenterPreference]);

  const handleBackendChange = useCallback((backend: PresenterBackend, badge: string) => {
    setActiveBackend(backend);
    setActiveBackendBadge(badge);
  }, []);

  // Keyboard bindings for live playtesting.
  useEffect(() => {
    const syncKeys = () => {
      const k = keysRef.current;
      let mx = 0;
      let my = 0;
      if (k.has('KeyA') || k.has('ArrowLeft')) mx -= 1;
      if (k.has('KeyD') || k.has('ArrowRight')) mx += 1;
      if (k.has('KeyW') || k.has('ArrowUp')) my -= 1;
      if (k.has('KeyS') || k.has('ArrowDown')) my += 1;
      inputRef.current.moveX = mx;
      inputRef.current.moveY = my;
      let btn = inputRef.current.buttons & (Buttons.PRIMARY | Buttons.SECONDARY);
      if (k.has('Space')) btn |= Buttons.DASH;
      if (k.has('KeyE')) btn |= Buttons.INTERACT;
      if (k.has('KeyQ')) btn |= Buttons.USE_ITEM;
      inputRef.current.buttons = btn;
    };

    const onDown = (e: KeyboardEvent) => {
      if (
        e.target instanceof HTMLInputElement ||
        e.target instanceof HTMLTextAreaElement ||
        e.target instanceof HTMLSelectElement
      ) {
        return;
      }
      keysRef.current.add(e.code);
      if (e.code === 'Space' || e.code.startsWith('Arrow')) {
        e.preventDefault();
      }
      syncKeys();
    };
    const onUp = (e: KeyboardEvent) => {
      keysRef.current.delete(e.code);
      syncKeys();
    };
    window.addEventListener('keydown', onDown);
    window.addEventListener('keyup', onUp);
    return () => {
      window.removeEventListener('keydown', onDown);
      window.removeEventListener('keyup', onUp);
    };
  }, []);

  const refreshWasmView = useCallback(
    (client: AetheriaWasmClient, mask: number) => {
      if (mode === 'compare') {
        const hA = handleARef.current;
        const hB = handleBRef.current;
        if (!hA || !hB) return;
        const imgA = client.renderRgba(hA, AB_W, AB_H, mask);
        const imgB = client.renderRgba(hB, AB_W, AB_H, mask);
        setVariantA((prev) => ({ ...prev, rgba: imgA }));
        setVariantB((prev) => ({ ...prev, rgba: imgB }));
        setDigest(client.getDigest(hB, 600));
      } else {
        const h = handleRef.current;
        if (!h) return;
        setRgba(client.renderRgba(h, RENDER_W, RENDER_H, mask));
        setRenderScene(client.exportRenderScene(h, RENDER_W, RENDER_H, mask));
        setDigest(client.getDigest(h, 600));
      }
    },
    [mode],
  );

  const initSession = useCallback(
    async (targetMode: ConsoleMode, targetLevel: LevelId, rawSeed: string) => {
      setPlaying(false);
      setReady(false);
      setError(null);
      setViolations([]);
      setCheckpoints([]);
      setReachability(null);
      setTick(0);
      setMaxTick(0);
      const { lo, hi } = parseSeedU64(rawSeed);

      if (targetMode === 'daemon') {
        try {
          const health = await daemonRef.current.health();
          setDaemonHealthy(health.ok);
          const loaded = await daemonRef.current.loadWorld(targetLevel);
          daemonWorldRef.current = loaded.world_id;
          setTick(loaded.tick);
          setStateHash(loaded.hash);
          const frame = await daemonRef.current.frame(loaded.world_id, RENDER_W, RENDER_H, layerMask);
          setPngBase64(frame.png_base64 ?? null);
          setRgba(null);
          setRenderScene(null);
          const dig = await daemonRef.current.digest(loaded.world_id, 600);
          setDigest(dig.digest);
          setKnobs([]);
          setReady(true);
        } catch (err) {
          setDaemonHealthy(false);
          setError(
            `Daemon HTTP unavailable at ${daemonRef.current.getBaseUrl()} (${err instanceof Error ? err.message : String(err)}). Start with: aetheria daemon --http 127.0.0.1:7420`,
          );
        }
        return;
      }

      try {
        let client = wasmRef.current;
        if (!client) {
          client = await AetheriaWasmClient.loadFromUrl('/aetheria_wasm.wasm');
          wasmRef.current = client;
        }
        if (handleRef.current) client.destroyWorld(handleRef.current);
        if (handleARef.current) client.destroyWorld(handleARef.current);
        if (handleBRef.current) client.destroyWorld(handleBRef.current);
        handleRef.current = 0;
        handleARef.current = 0;
        handleBRef.current = 0;

        if (targetMode === 'compare') {
          const hA = client.createWorld(targetLevel, lo, hi, 60);
          const hB = client.createWorld(targetLevel, lo, hi, 60);
          handleARef.current = hA;
          handleBRef.current = hB;
          const stepA = client.step(hA, 0, 0, 32767, 0, 0, 0);
          const stepB = client.step(hB, 0, 0, 32767, 0, 0, 0);
          setVariantA({
            label: 'Variant A · Baseline',
            rgba: client.renderRgba(hA, AB_W, AB_H, layerMask),
            tick: stepA.tick,
            hash: stepA.hash,
            hpBp: stepA.player_hp_bp,
            maxHpBp: stepA.player_max_hp_bp,
            entityCount: stepA.entity_count,
            violationCount: stepA.violations.length,
          });
          setVariantB({
            label: 'Variant B · Tuned',
            rgba: client.renderRgba(hB, AB_W, AB_H, layerMask),
            tick: stepB.tick,
            hash: stepB.hash,
            hpBp: stepB.player_hp_bp,
            maxHpBp: stepB.player_max_hp_bp,
            entityCount: stepB.entity_count,
            violationCount: stepB.violations.length,
          });
          setTick(stepB.tick);
          setMaxTick(stepB.tick);
          setStateHash(stepB.hash);
          setCheckpoints(stepB.checkpoint_ticks ?? []);
          setKnobs(client.getKnobs(hB));
          setDigest(client.getDigest(hB, 600));
          setPngBase64(null);
          setLastPatchSummary('Adjust any knob in the right drawer to compare Variant B against Variant A.');
        } else {
          const h = client.createWorld(targetLevel, lo, hi, 60);
          handleRef.current = h;
          const initial = client.step(h, 0, 0, 32767, 0, 0, 0);
          setTick(initial.tick);
          setMaxTick(initial.tick);
          setStateHash(initial.hash);
          setCheckpoints(initial.checkpoint_ticks ?? []);
          setViolations(initial.violations ?? []);
          setKnobs(client.getKnobs(h));
          setRgba(client.renderRgba(h, RENDER_W, RENDER_H, layerMask));
          setRenderScene(client.exportRenderScene(h, RENDER_W, RENDER_H, layerMask));
          setPngBase64(null);
          setDigest(client.getDigest(h, 600));
        }
        setReady(true);
      } catch (err) {
        setError(
          `WASM load failed (${err instanceof Error ? err.message : String(err)}). Run: cd viewer && bun run sync-wasm`,
        );
      }
    },
    [layerMask],
  );

  useEffect(() => {
    void initSession(mode, levelId, seedInput);
    // Re-init on mode/level change only; explicit Reset reloads seed edits.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [mode, levelId]);

  useEffect(() => {
    if (!ready) return;
    if (mode === 'daemon') {
      const wid = daemonWorldRef.current;
      if (!wid) return;
      void daemonRef.current
        .frame(wid, RENDER_W, RENDER_H, layerMask)
        .then((f) => setPngBase64(f.png_base64 ?? null))
        .catch(() => {});
    } else if (wasmRef.current) {
      refreshWasmView(wasmRef.current, layerMask);
    }
  }, [layerMask, mode, ready, refreshWasmView]);

  const performStep = useCallback(
    async (ticks: number) => {
      const inp = inputRef.current;
      if (mode === 'daemon') {
        const wid = daemonWorldRef.current;
        if (!wid) return;
        const stepRes = await daemonRef.current.step(wid, ticks, [
          {
            player_id: 0,
            move_x: inp.moveX,
            move_y: inp.moveY,
            aim_x: inp.aimX,
            aim_y: inp.aimY,
            buttons: inp.buttons,
          },
        ]);
        setTick(stepRes.tick);
        setMaxTick((prev) => Math.max(prev, stepRes.tick));
        setStateHash(stepRes.hash);
        if (stepRes.checkpoint_ticks) setCheckpoints(stepRes.checkpoint_ticks);
        if (stepRes.violations?.length) {
          setViolations((prev) => [...prev, ...stepRes.violations]);
        }
        const frame = await daemonRef.current.frame(wid, RENDER_W, RENDER_H, layerMask);
        setPngBase64(frame.png_base64 ?? null);
        const dig = await daemonRef.current.digest(wid, 600);
        setDigest(dig.digest);
        return;
      }

      const client = wasmRef.current;
      if (!client) return;

      if (mode === 'compare') {
        const hA = handleARef.current;
        const hB = handleBRef.current;
        if (!hA || !hB) return;
        const sA = client.step(hA, inp.moveX, inp.moveY, inp.aimX, inp.aimY, inp.buttons, ticks);
        const sB = client.step(hB, inp.moveX, inp.moveY, inp.aimX, inp.aimY, inp.buttons, ticks);
        const shake = audioRef.current.ingest(sB.presentation_cues ?? []);
        if (shake > 0) shakeRef.current = Math.max(shakeRef.current, shake);
        setVariantA((prev) => ({
          ...prev,
          rgba: client.renderRgba(hA, AB_W, AB_H, layerMask),
          tick: sA.tick,
          hash: sA.hash,
          hpBp: sA.player_hp_bp,
          maxHpBp: sA.player_max_hp_bp,
          entityCount: sA.entity_count,
          violationCount: prev.violationCount + (sA.violations?.length ?? 0),
        }));
        setVariantB((prev) => ({
          ...prev,
          rgba: client.renderRgba(hB, AB_W, AB_H, layerMask),
          tick: sB.tick,
          hash: sB.hash,
          hpBp: sB.player_hp_bp,
          maxHpBp: sB.player_max_hp_bp,
          entityCount: sB.entity_count,
          violationCount: prev.violationCount + (sB.violations?.length ?? 0),
        }));
        setTick(sB.tick);
        setMaxTick((prev) => Math.max(prev, sB.tick));
        setStateHash(sB.hash);
        if (sB.checkpoint_ticks) setCheckpoints(sB.checkpoint_ticks);
        if (sB.violations?.length) {
          setViolations((prev) => [...prev, ...sB.violations]);
        }
        setDigest(client.getDigest(hB, 600));
        return;
      }

      const h = handleRef.current;
      if (!h) return;
      const res = client.step(h, inp.moveX, inp.moveY, inp.aimX, inp.aimY, inp.buttons, ticks);
      const shake = audioRef.current.ingest(res.presentation_cues ?? []);
      if (shake > 0) shakeRef.current = Math.max(shakeRef.current, shake);
      setTick(res.tick);
      setMaxTick((prev) => Math.max(prev, res.tick));
      setStateHash(res.hash);
      if (res.checkpoint_ticks) setCheckpoints(res.checkpoint_ticks);
      if (res.violations?.length) {
        setViolations((prev) => [...prev, ...res.violations]);
      }
      setRgba(client.renderRgba(h, RENDER_W, RENDER_H, layerMask));
      setRenderScene(client.exportRenderScene(h, RENDER_W, RENDER_H, layerMask));
      if (ticks > 1 || res.tick % 6 === 0) {
        setDigest(client.getDigest(h, 600));
      }
    },
    [layerMask, mode],
  );

  // 60 Hz requestAnimationFrame loop while playing.
  useEffect(() => {
    if (!playing || !ready) return;
    let cancelled = false;
    let rafId = 0;

    const frameLoop = () => {
      if (cancelled) return;
      const now = performance.now();
      fpsCounterRef.current.frames += 1;
      if (now - fpsCounterRef.current.lastTs >= 500) {
        setFps((fpsCounterRef.current.frames * 1000) / (now - fpsCounterRef.current.lastTs));
        fpsCounterRef.current.frames = 0;
        fpsCounterRef.current.lastTs = now;
      }
      shakeRef.current *= 0.86;
      setShakeAmp(shakeRef.current > 0.2 ? shakeRef.current : 0);

      void performStep(1).catch((err) => {
        setError(err instanceof Error ? err.message : String(err));
        setPlaying(false);
      });
      rafId = window.requestAnimationFrame(frameLoop);
    };
    rafId = window.requestAnimationFrame(frameLoop);
    return () => {
      cancelled = true;
      window.cancelAnimationFrame(rafId);
    };
  }, [playing, ready, performStep]);

  const handleScrub = useCallback(
    async (targetTick: number) => {
      setPlaying(false);
      try {
        if (mode === 'daemon') {
          const wid = daemonWorldRef.current;
          if (!wid) return;
          const rew = await daemonRef.current.rewind(wid, targetTick);
          setTick(rew.tick);
          setStateHash(rew.hash);
          const frame = await daemonRef.current.frame(wid, RENDER_W, RENDER_H, layerMask);
          setPngBase64(frame.png_base64 ?? null);
          const dig = await daemonRef.current.digest(wid, 600);
          setDigest(dig.digest);
        } else if (wasmRef.current) {
          if (mode === 'compare' && handleARef.current && handleBRef.current) {
            const rewA = wasmRef.current.rewind(handleARef.current, targetTick);
            const rewB = wasmRef.current.rewind(handleBRef.current, targetTick);
            setTick(rewB.tick);
            setStateHash(rewB.hash);
            setVariantA((prev) => ({
              ...prev,
              tick: rewA.tick,
              hash: rewA.hash,
              rgba: wasmRef.current!.renderRgba(handleARef.current, AB_W, AB_H, layerMask),
            }));
            setVariantB((prev) => ({
              ...prev,
              tick: rewB.tick,
              hash: rewB.hash,
              rgba: wasmRef.current!.renderRgba(handleBRef.current, AB_W, AB_H, layerMask),
            }));
            setDigest(wasmRef.current.getDigest(handleBRef.current, 600));
          } else if (handleRef.current) {
            const rew = wasmRef.current.rewind(handleRef.current, targetTick);
            setTick(rew.tick);
            setStateHash(rew.hash);
            setRgba(wasmRef.current.renderRgba(handleRef.current, RENDER_W, RENDER_H, layerMask));
            setRenderScene(
              wasmRef.current.exportRenderScene(handleRef.current, RENDER_W, RENDER_H, layerMask),
            );
            setDigest(wasmRef.current.getDigest(handleRef.current, 600));
          }
        }
      } catch (err) {
        setError(err instanceof Error ? err.message : String(err));
      }
    },
    [layerMask, mode],
  );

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
    [mode],
  );

  const handleResetKnobs = useCallback(() => {
    for (const k of knobs) {
      if (k.baseline !== undefined && k.value !== k.baseline) {
        handlePatchKnob(k, k.baseline);
      }
    }
    setLastPatchSummary('Reset all Variant B knobs back to baseline.');
  }, [knobs, handlePatchKnob]);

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
  }, [mode, levelId]);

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
  }, []);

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
    [mode, levelId],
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
  }, [mode]);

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
    [mode],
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
  }, [mode, levelId, tick]);

  const violationTicks = Array.from(new Set(violations.map((v) => v.tick)));

  return (
    <div className="app-shell">
      <TopBar
        mode={mode}
        onModeChange={setMode}
        levelId={levelId}
        onLevelChange={setLevelId}
        seedInput={seedInput}
        onSeedInputChange={setSeedInput}
        onReset={() => void initSession(mode, levelId, seedInput)}
        playing={playing}
        onTogglePlay={() => setPlaying((p) => !p)}
        onStep={(n) => void performStep(n)}
        muted={muted}
        onToggleMute={() => setMuted((m) => !m)}
        presenterPreference={presenterPreference}
        onPresenterPreferenceChange={setPresenterPreference}
        activeBackendBadge={activeBackendBadge}
        onExportReplay={() => void handleExportReplay()}
        tick={tick}
        stateHash={stateHash}
        fps={fps}
        daemonHealthy={daemonHealthy}
        ready={ready}
      />

      {error && <div className="error-banner">{error}</div>}

      <main className="workspace-grid">
        <div className="center-column">
          <div className="viewport-area">
            <OverlayControls layerMask={layerMask} onChange={setLayerMask} />

            {mode === 'compare' ? (
              <ABCompareView
                width={AB_W}
                height={AB_H}
                variantA={variantA}
                variantB={variantB}
                summary={lastPatchSummary}
              />
            ) : (
              <ViewportCanvas
                width={RENDER_W}
                height={RENDER_H}
                rgba={rgba}
                scene={mode === 'wasm' ? renderScene : null}
                pngBase64={pngBase64}
                shakeAmplitude={shakeAmp}
                inputRef={inputRef}
                showControlsHint
                presenterPreference={presenterPreference}
                onBackendChange={handleBackendChange}
                badges={[
                  {
                    label:
                      mode === 'wasm'
                        ? `WASM · ${activeBackendBadge}`
                        : 'DAEMON HTTP · PNG',
                    tone:
                      mode === 'wasm'
                        ? activeBackend === 'webgpu'
                          ? 'ok'
                          : activeBackend === 'webgl2'
                            ? 'warn'
                            : 'neutral'
                        : daemonHealthy
                          ? 'ok'
                          : 'warn',
                  },
                ]}
              />
            )}
          </div>

          <TimelineScrubber
            currentTick={tick}
            maxTick={maxTick}
            checkpoints={checkpoints}
            violationTicks={violationTicks}
            onScrub={(t) => void handleScrub(t)}
            disabled={!ready}
          />

          <InspectorDock
            digest={digest}
            violations={violations}
            reachability={reachability}
            onRunReachability={() => void handleRunReachability()}
            benchmark={benchmark}
            benchmarkRunning={benchmarkRunning}
            onRunBenchmark={handleRunBenchmark}
            benchmarkSupported={mode !== 'daemon' && Boolean(wasmRef.current)}
            daemonMode={mode === 'daemon'}
            sweepReport={sweepReport}
            sweepRunning={sweepRunning}
            onRunSweep={(n) => void handleRunSweep(n)}
            guardrailReport={guardrailReport}
            guardrailRunning={guardrailRunning}
            onRunGuardrails={() => void handleRunGuardrails()}
            worktreeReport={worktreeReport}
            worktreeRunning={worktreeRunning}
            onAuditWorktree={(role, files) => void handleAuditWorktree(role, files)}
          />
        </div>

        <KnobDrawer
          knobs={knobs}
          onPatch={handlePatchKnob}
          onResetAll={handleResetKnobs}
          disabled={!ready || mode === 'daemon'}
          title={mode === 'compare' ? 'Variant B Knobs' : 'Parameter Knobs'}
        />
      </main>
    </div>
  );
}
