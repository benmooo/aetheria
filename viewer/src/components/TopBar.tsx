import { useState } from 'react';
import type { PresenterPreference } from '../engine/presenter';
import type { ConsoleMode, LevelId } from '../engine/types';

export interface TopBarProps {
  mode: ConsoleMode;
  onModeChange: (mode: ConsoleMode) => void;
  levelId: LevelId;
  onLevelChange: (level: LevelId) => void;
  seedInput: string;
  onSeedInputChange: (seed: string) => void;
  onReset: () => void;
  playing: boolean;
  onTogglePlay: () => void;
  onStep: (ticks: number) => void;
  muted: boolean;
  onToggleMute: () => void;
  presenterPreference: PresenterPreference;
  onPresenterPreferenceChange: (pref: PresenterPreference) => void;
  activeBackendBadge: string;
  onExportReplay: () => void;
  tick: number;
  stateHash: string;
  fps: number;
  daemonHealthy: boolean | null;
  ready: boolean;
}

export function TopBar(props: TopBarProps) {
  const [copied, setCopied] = useState(false);

  const copyHash = () => {
    if (!props.stateHash || typeof navigator === 'undefined') return;
    void navigator.clipboard?.writeText(props.stateHash);
    setCopied(true);
    window.setTimeout(() => setCopied(false), 900);
  };

  const shortHash = props.stateHash ? `${props.stateHash.slice(0, 10)}…` : '—';

  return (
    <header className="topbar">
      <div className="brand">
        <div className="brand-mark" />
        <div>
          <div className="brand-title">Aetheria</div>
          <div className="brand-sub">Director Console</div>
        </div>
      </div>

      <div className="seg-group" role="tablist" aria-label="Runtime mode">
        <button
          type="button"
          className={`seg-btn ${props.mode === 'wasm' ? 'active' : ''}`}
          onClick={() => props.onModeChange('wasm')}
        >
          WASM Local
        </button>
        <button
          type="button"
          className={`seg-btn ${props.mode === 'daemon' ? 'active' : ''}`}
          onClick={() => props.onModeChange('daemon')}
        >
          Daemon HTTP
        </button>
        <button
          type="button"
          className={`seg-btn ${props.mode === 'compare' ? 'active' : ''}`}
          onClick={() => props.onModeChange('compare')}
        >
          A/B Compare
        </button>
      </div>

      <select
        className="select"
        aria-label="Level"
        value={props.levelId}
        onChange={(e) => props.onLevelChange(e.target.value as LevelId)}
      >
        <option value="floor_01_hub">floor_01_hub</option>
        <option value="floor_01_benchmark">floor_01_benchmark</option>
      </select>

      <input
        className="input"
        style={{ width: 150 }}
        aria-label="World seed"
        value={props.seedInput}
        onChange={(e) => props.onSeedInputChange(e.target.value)}
        placeholder="0xae74e21a00000001"
      />

      <button type="button" className="btn" onClick={props.onReset} disabled={!props.ready}>
        Reset
      </button>

      <button
        type="button"
        className={`btn ${props.playing ? 'danger' : 'primary'}`}
        onClick={props.onTogglePlay}
        disabled={!props.ready}
      >
        {props.playing ? 'Pause' : 'Play'}
      </button>

      <div className="seg-group" aria-label="Step controls">
        <button
          type="button"
          className="seg-btn"
          onClick={() => props.onStep(1)}
          disabled={!props.ready}
        >
          +1
        </button>
        <button
          type="button"
          className="seg-btn"
          onClick={() => props.onStep(10)}
          disabled={!props.ready}
        >
          +10
        </button>
        <button
          type="button"
          className="seg-btn"
          onClick={() => props.onStep(60)}
          disabled={!props.ready}
        >
          +60
        </button>
      </div>

      <button type="button" className="btn" onClick={props.onToggleMute}>
        {props.muted ? 'SFX Off' : 'SFX On'}
      </button>

      <select
        className="select"
        aria-label="Presentation backend"
        value={props.presenterPreference}
        onChange={(e) => props.onPresenterPreferenceChange(e.target.value as PresenterPreference)}
        title={`Active presenter: ${props.activeBackendBadge}`}
      >
        <option value="auto">GPU: Auto</option>
        <option value="webgpu">GPU: WebGPU</option>
        <option value="webgl2">GPU: WebGL2</option>
        <option value="cpu">GPU: Tier-1 CPU</option>
      </select>

      <button
        type="button"
        className="btn"
        onClick={props.onExportReplay}
        disabled={!props.ready}
      >
        Export .replay.json
      </button>

      <div className="telemetry-strip">
        {props.mode === 'daemon' && (
          <span
            className={`badge ${
              props.daemonHealthy === true
                ? 'ok'
                : props.daemonHealthy === false
                  ? 'danger'
                  : 'warn'
            }`}
          >
            {props.daemonHealthy === true
              ? 'RPC OK'
              : props.daemonHealthy === false
                ? 'RPC OFF'
                : 'RPC…'}
          </span>
        )}
        <span className="badge">T:{props.tick}</span>
        <span
          className="badge clickable"
          title={props.stateHash || 'Click to copy BLAKE3 hash'}
          onClick={copyHash}
        >
          {copied ? 'COPIED' : shortHash}
        </span>
        <span className="badge">{props.fps.toFixed(0)} FPS</span>
      </div>
    </header>
  );
}
