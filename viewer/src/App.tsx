import { useRef } from 'react';
import { ABCompareView } from './components/ABCompareView';
import { InspectorDock } from './components/InspectorDock';
import { KnobDrawer } from './components/KnobDrawer';
import { OverlayControls } from './components/OverlayControls';
import { TimelineScrubber } from './components/TimelineScrubber';
import { TopBar } from './components/TopBar';
import { ViewportCanvas } from './components/ViewportCanvas';
import { useAudioSettings } from './hooks/useAudioSettings';
import { AB_H, AB_W, RENDER_H, RENDER_W, useDirectorSession } from './hooks/useDirectorSession';
import { useDirectorTools } from './hooks/useDirectorTools';
import { useKeyboardInput } from './hooks/useKeyboardInput';

export function App() {
  const inputRef = useKeyboardInput();
  const audio = useAudioSettings();
  const resetToolsRef = useRef<() => void>(() => {});

  const session = useDirectorSession({
    inputRef,
    audioRef: audio.audioRef,
    shakeRef: audio.shakeRef,
    setShakeAmp: audio.setShakeAmp,
    onResetTools: () => resetToolsRef.current(),
  });

  const tools = useDirectorTools({
    mode: session.mode,
    levelId: session.levelId,
    tick: session.tick,
    stateHash: session.stateHash,
    violations: session.violations,
    knobs: session.knobs,
    setKnobs: session.setKnobs,
    setStateHash: session.setStateHash,
    setVariantB: session.setVariantB,
    setLastPatchSummary: session.setLastPatchSummary,
    setError: session.setError,
    wasmRef: session.wasmRef,
    handleRef: session.handleRef,
    handleBRef: session.handleBRef,
    daemonRef: session.daemonRef,
    daemonWorldRef: session.daemonWorldRef,
  });
  resetToolsRef.current = tools.resetReachability;

  const violationTicks = Array.from(new Set(session.violations.map((v) => v.tick)));

  return (
    <div className="app-shell">
      <TopBar
        mode={session.mode}
        onModeChange={session.setMode}
        levelId={session.levelId}
        onLevelChange={session.setLevelId}
        seedInput={session.seedInput}
        onSeedInputChange={session.setSeedInput}
        onReset={() => void session.initSession(session.mode, session.levelId, session.seedInput)}
        playing={session.playing}
        onTogglePlay={() => session.setPlaying((p) => !p)}
        onStep={(n) => void session.performStep(n)}
        muted={audio.muted}
        onToggleMute={() => audio.setMuted((m) => !m)}
        presenterPreference={audio.presenterPreference}
        onPresenterPreferenceChange={audio.setPresenterPreference}
        activeBackendBadge={audio.activeBackendBadge}
        onExportReplay={() => void tools.handleExportReplay()}
        tick={session.tick}
        stateHash={session.stateHash}
        fps={session.fps}
        daemonHealthy={session.daemonHealthy}
        ready={session.ready}
      />

      {session.error && <div className="error-banner">{session.error}</div>}

      <main className="workspace-grid">
        <div className="center-column">
          <div className="viewport-area">
            <OverlayControls layerMask={session.layerMask} onChange={session.setLayerMask} />

            {session.mode === 'compare' ? (
              <ABCompareView
                width={AB_W}
                height={AB_H}
                variantA={session.variantA}
                variantB={session.variantB}
                summary={session.lastPatchSummary}
              />
            ) : (
              <ViewportCanvas
                width={RENDER_W}
                height={RENDER_H}
                rgba={session.rgba}
                scene={session.mode === 'wasm' ? session.renderScene : null}
                pngBase64={session.pngBase64}
                shakeAmplitude={audio.shakeAmp}
                inputRef={inputRef}
                showControlsHint
                presenterPreference={audio.presenterPreference}
                onBackendChange={audio.handleBackendChange}
                badges={[
                  {
                    label:
                      session.mode === 'wasm'
                        ? `WASM · ${audio.activeBackendBadge}`
                        : 'DAEMON HTTP · PNG',
                    tone:
                      session.mode === 'wasm'
                        ? audio.activeBackend === 'webgpu'
                          ? 'ok'
                          : audio.activeBackend === 'webgl2'
                            ? 'warn'
                            : 'neutral'
                        : session.daemonHealthy
                          ? 'ok'
                          : 'warn',
                  },
                ]}
              />
            )}
          </div>

          <TimelineScrubber
            currentTick={session.tick}
            maxTick={session.maxTick}
            checkpoints={session.checkpoints}
            violationTicks={violationTicks}
            onScrub={(t) => void session.handleScrub(t)}
            disabled={!session.ready}
          />

          <InspectorDock
            digest={session.digest}
            violations={session.violations}
            reachability={tools.reachability}
            onRunReachability={() => void tools.handleRunReachability()}
            benchmark={tools.benchmark}
            benchmarkRunning={tools.benchmarkRunning}
            onRunBenchmark={tools.handleRunBenchmark}
            benchmarkSupported={session.mode !== 'daemon' && Boolean(session.wasmRef.current)}
            daemonMode={session.mode === 'daemon'}
            sweepReport={tools.sweepReport}
            sweepRunning={tools.sweepRunning}
            onRunSweep={(n) => void tools.handleRunSweep(n)}
            guardrailReport={tools.guardrailReport}
            guardrailRunning={tools.guardrailRunning}
            onRunGuardrails={() => void tools.handleRunGuardrails()}
            worktreeReport={tools.worktreeReport}
            worktreeRunning={tools.worktreeRunning}
            onAuditWorktree={(role, files) => void tools.handleAuditWorktree(role, files)}
            currentTick={session.tick}
            currentHash={session.stateHash}
            traceReport={tools.traceReport}
            traceRunning={tools.traceRunning}
            onRunTrace={(fromTick, toTick, maxEntities) =>
              void tools.handleRunTrace(fromTick, toTick, maxEntities)
            }
            branchCompare={tools.branchCompare}
            branchRunning={tools.branchRunning}
            onRunBranchCompare={(params) => void tools.handleRunBranchCompare(params)}
          />
        </div>

        <KnobDrawer
          knobs={session.knobs}
          onPatch={tools.handlePatchKnob}
          onResetAll={tools.handleResetKnobs}
          disabled={!session.ready || session.mode === 'daemon'}
          title={session.mode === 'compare' ? 'Variant B Knobs' : 'Parameter Knobs'}
        />
      </main>
    </div>
  );
}
