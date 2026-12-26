import { useEffect, useRef, useState } from 'react';
import {
  BACKEND_BADGE_LABELS,
  createPresenterChain,
  type FramePresenter,
  type PresenterBackend,
  type PresenterPreference,
  type RenderScene,
} from '../engine/presenter';
import { Buttons, type InputSnapshot } from '../engine/types';

export interface ViewportCanvasProps {
  width: number;
  height: number;
  rgba?: Uint8Array | null;
  scene?: RenderScene | null;
  pngBase64?: string | null;
  shakeAmplitude?: number;
  inputRef?: React.MutableRefObject<InputSnapshot>;
  badges?: Array<{ label: string; tone?: 'ok' | 'warn' | 'danger' | 'neutral' }>;
  showControlsHint?: boolean;
  presenterPreference?: PresenterPreference;
  onBackendChange?: (backend: PresenterBackend, badge: string) => void;
}

export function ViewportCanvas({
  width,
  height,
  rgba,
  scene,
  pngBase64,
  shakeAmplitude = 0,
  inputRef,
  badges,
  showControlsHint,
  presenterPreference = 'auto',
  onBackendChange,
}: ViewportCanvasProps) {
  const canvasRef = useRef<HTMLCanvasElement | null>(null);
  const presenterRef = useRef<FramePresenter | null>(null);
  const latestRgbaRef = useRef<Uint8Array | null>(rgba ?? null);
  const latestSceneRef = useRef<RenderScene | null>(scene ?? null);
  const [activeBackend, setActiveBackend] = useState<PresenterBackend>('cpu');

  latestRgbaRef.current = rgba ?? null;
  latestSceneRef.current = scene ?? null;

  // Recreate the live GPU/CPU presenter whenever the canvas element remounts
  // (keyed on `presenterPreference` so HTMLCanvasElement never mixes WebGPU/WebGL2/2D contexts).
  useEffect(() => {
    if (pngBase64) return;
    const canvas = canvasRef.current;
    if (!canvas) return;
    let cancelled = false;

    void createPresenterChain(canvas, width, height, {
      preference: presenterPreference,
      pixelated: true,
    }).then((result) => {
      if (cancelled) {
        result.presenter.dispose();
        return;
      }
      presenterRef.current = result.presenter;
      setActiveBackend(result.backend);
      onBackendChange?.(result.backend, result.badge);

      const pendingScene = latestSceneRef.current;
      const pendingRgba = latestRgbaRef.current;
      if (pendingScene && result.presenter.presentScene) {
        result.presenter.presentScene(pendingScene);
      } else if (pendingRgba && pendingRgba.byteLength === width * height * 4) {
        result.presenter.presentRgba(pendingRgba, width, height);
      }
    });

    return () => {
      cancelled = true;
      presenterRef.current?.dispose();
      presenterRef.current = null;
    };
  }, [presenterPreference, pngBase64, width, height, onBackendChange]);

  useEffect(() => {
    if (pngBase64) return;
    const presenter = presenterRef.current;
    if (!presenter) return;
    if (scene && presenter.presentScene) {
      presenter.presentScene(scene);
    } else if (rgba && rgba.byteLength === width * height * 4) {
      presenter.presentRgba(rgba, width, height);
    }
  }, [scene, rgba, width, height, pngBase64]);

  const handleMouseMove = (e: React.MouseEvent<HTMLElement>) => {
    if (!inputRef) return;
    const rect = e.currentTarget.getBoundingClientRect();
    const dx = e.clientX - (rect.left + rect.width * 0.5);
    const dy = e.clientY - (rect.top + rect.height * 0.5);
    const len = Math.hypot(dx, dy) || 1;
    inputRef.current.aimX = Math.round((dx / len) * 32767);
    inputRef.current.aimY = Math.round((dy / len) * 32767);
  };

  const handleMouseDown = (e: React.MouseEvent<HTMLElement>) => {
    if (!inputRef) return;
    if (e.button === 0) inputRef.current.buttons |= Buttons.PRIMARY;
    if (e.button === 2) inputRef.current.buttons |= Buttons.SECONDARY;
  };

  const handleMouseUp = (e: React.MouseEvent<HTMLElement>) => {
    if (!inputRef) return;
    if (e.button === 0) inputRef.current.buttons &= ~Buttons.PRIMARY;
    if (e.button === 2) inputRef.current.buttons &= ~Buttons.SECONDARY;
  };

  const shakeX = shakeAmplitude > 0.2 ? Math.sin(performance.now() * 0.08) * shakeAmplitude : 0;
  const shakeY = shakeAmplitude > 0.2 ? Math.cos(performance.now() * 0.11) * shakeAmplitude : 0;
  const transform =
    shakeAmplitude > 0.2 ? `translate(${shakeX.toFixed(1)}px, ${shakeY.toFixed(1)}px)` : undefined;

  const displayBadges = [...(badges ?? [])];
  if (!pngBase64 && !displayBadges.some((b) => b.label.includes(BACKEND_BADGE_LABELS[activeBackend]))) {
    displayBadges.push({
      label: BACKEND_BADGE_LABELS[activeBackend],
      tone: activeBackend === 'webgpu' ? 'ok' : activeBackend === 'webgl2' ? 'warn' : 'neutral',
    });
  }

  return (
    <div className="viewport-frame">
      {displayBadges.length > 0 && (
        <div className="viewport-status-banner">
          {displayBadges.map((b) => (
            <span
              key={b.label}
              className={`badge ${b.tone && b.tone !== 'neutral' ? b.tone : ''}`}
            >
              {b.label}
            </span>
          ))}
        </div>
      )}
      {pngBase64 ? (
        <img
          src={`data:image/png;base64,${pngBase64}`}
          alt="Daemon rendered frame"
          width={width}
          height={height}
          className="viewport-canvas"
          style={{ transform }}
          draggable={false}
          onMouseMove={handleMouseMove}
          onMouseDown={handleMouseDown}
          onMouseUp={handleMouseUp}
          onMouseLeave={() => {
            if (inputRef) {
              inputRef.current.buttons &= ~(Buttons.PRIMARY | Buttons.SECONDARY);
            }
          }}
          onContextMenu={(e) => e.preventDefault()}
        />
      ) : (
        <canvas
          key={presenterPreference}
          ref={canvasRef}
          width={width}
          height={height}
          className="viewport-canvas"
          style={{ transform }}
          onMouseMove={handleMouseMove}
          onMouseDown={handleMouseDown}
          onMouseUp={handleMouseUp}
          onMouseLeave={() => {
            if (inputRef) {
              inputRef.current.buttons &= ~(Buttons.PRIMARY | Buttons.SECONDARY);
            }
          }}
          onContextMenu={(e) => e.preventDefault()}
        />
      )}
      {showControlsHint && (
        <div className="viewport-hint">
          WASD/Arrows Move · Mouse Aim · LMB Primary · RMB Secondary · Space Dash · E Interact · Q Potion
        </div>
      )}
    </div>
  );
}
