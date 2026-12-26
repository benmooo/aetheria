import {
  useCallback,
  useEffect,
  useRef,
  useState,
  type Dispatch,
  type MutableRefObject,
  type SetStateAction,
} from 'react';
import { type VariantViewState } from '../components/ABCompareView';
import { type AudioCueSynth } from '../engine/audioCues';
import { DaemonHttpClient } from '../engine/daemonClient';
import { type RenderScene } from '../engine/presenter';
import {
  DEFAULT_BENCHMARK_SEED,
  LayerMask,
  parseSeedU64,
  type ConsoleMode,
  type InputSnapshot,
  type KnobDescriptor,
  type LevelId,
  type SemanticDigest,
  type ViolationRecord,
} from '../engine/types';
import { AetheriaWasmClient } from '../engine/wasmClient';

export const RENDER_W = 480;
export const RENDER_H = 320;
export const AB_W = 360;
export const AB_H = 240;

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

export interface UseDirectorSessionParams {
  inputRef: MutableRefObject<InputSnapshot>;
  audioRef: MutableRefObject<AudioCueSynth>;
  shakeRef: MutableRefObject<number>;
  setShakeAmp: Dispatch<SetStateAction<number>>;
  onResetTools?: () => void;
}

export function useDirectorSession({
  inputRef,
  audioRef,
  shakeRef,
  setShakeAmp,
  onResetTools,
}: UseDirectorSessionParams) {
  const [mode, setMode] = useState<ConsoleMode>('wasm');
  const [levelId, setLevelId] = useState<LevelId>('floor_01_hub');
  const [seedInput, setSeedInput] = useState(DEFAULT_BENCHMARK_SEED);
  const [layerMask, setLayerMask] = useState<number>(LayerMask.DEFAULT_DEBUG);
  const [playing, setPlaying] = useState(false);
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
  const [digest, setDigest] = useState<SemanticDigest | null>(null);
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
  const fpsCounterRef = useRef<{ frames: number; lastTs: number }>({
    frames: 0,
    lastTs: performance.now(),
  });
  const onResetToolsRef = useRef(onResetTools);
  onResetToolsRef.current = onResetTools;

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
      onResetToolsRef.current?.();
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
    [layerMask, mode, inputRef, audioRef, shakeRef],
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
  }, [playing, ready, performStep, shakeRef, setShakeAmp]);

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

  return {
    mode,
    setMode,
    levelId,
    setLevelId,
    seedInput,
    setSeedInput,
    layerMask,
    setLayerMask,
    playing,
    setPlaying,
    error,
    setError,
    fps,
    ready,
    tick,
    maxTick,
    stateHash,
    setStateHash,
    checkpoints,
    violations,
    rgba,
    renderScene,
    pngBase64,
    digest,
    knobs,
    setKnobs,
    daemonHealthy,
    variantA,
    variantB,
    setVariantB,
    lastPatchSummary,
    setLastPatchSummary,
    wasmRef,
    handleRef,
    handleBRef,
    daemonRef,
    daemonWorldRef,
    initSession,
    performStep,
    handleScrub,
  };
}
