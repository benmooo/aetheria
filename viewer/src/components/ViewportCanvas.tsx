import { useEffect, useRef } from 'react';
import { Buttons, type InputSnapshot } from '../engine/types';

export interface ViewportCanvasProps {
  width: number;
  height: number;
  rgba?: Uint8Array | null;
  pngBase64?: string | null;
  shakeAmplitude?: number;
  inputRef?: React.MutableRefObject<InputSnapshot>;
  badges?: Array<{ label: string; tone?: 'ok' | 'warn' | 'danger' | 'neutral' }>;
  showControlsHint?: boolean;
}

export function ViewportCanvas({
  width,
  height,
  rgba,
  pngBase64,
  shakeAmplitude = 0,
  inputRef,
  badges,
  showControlsHint,
}: ViewportCanvasProps) {
  const canvasRef = useRef<HTMLCanvasElement | null>(null);
  const imgRef = useRef<HTMLImageElement | null>(null);

  useEffect(() => {
    const canvas = canvasRef.current;
    if (!canvas || !rgba || rgba.length !== width * height * 4) return;
    const ctx = canvas.getContext('2d');
    if (!ctx) return;
    const clamped = new Uint8ClampedArray(rgba.buffer, rgba.byteOffset, rgba.byteLength);
    const imageData = new ImageData(new Uint8ClampedArray(clamped), width, height);
    ctx.putImageData(imageData, 0, 0);
  }, [rgba, width, height]);

  useEffect(() => {
    if (!pngBase64 || !canvasRef.current) return;
    const canvas = canvasRef.current;
    const ctx = canvas.getContext('2d');
    if (!ctx) return;
    if (!imgRef.current) {
      imgRef.current = new Image();
    }
    const img = imgRef.current;
    img.onload = () => {
      ctx.imageSmoothingEnabled = false;
      ctx.clearRect(0, 0, width, height);
      ctx.drawImage(img, 0, 0, width, height);
    };
    img.src = `data:image/png;base64,${pngBase64}`;
  }, [pngBase64, width, height]);

  const handleMouseMove = (e: React.MouseEvent<HTMLCanvasElement>) => {
    if (!inputRef || !canvasRef.current) return;
    const rect = canvasRef.current.getBoundingClientRect();
    const dx = e.clientX - (rect.left + rect.width * 0.5);
    const dy = e.clientY - (rect.top + rect.height * 0.5);
    const len = Math.hypot(dx, dy) || 1;
    inputRef.current.aimX = Math.round((dx / len) * 32767);
    inputRef.current.aimY = Math.round((dy / len) * 32767);
  };

  const handleMouseDown = (e: React.MouseEvent<HTMLCanvasElement>) => {
    if (!inputRef) return;
    if (e.button === 0) inputRef.current.buttons |= Buttons.PRIMARY;
    if (e.button === 2) inputRef.current.buttons |= Buttons.SECONDARY;
  };

  const handleMouseUp = (e: React.MouseEvent<HTMLCanvasElement>) => {
    if (!inputRef) return;
    if (e.button === 0) inputRef.current.buttons &= ~Buttons.PRIMARY;
    if (e.button === 2) inputRef.current.buttons &= ~Buttons.SECONDARY;
  };

  const shakeX = shakeAmplitude > 0.2 ? Math.sin(performance.now() * 0.08) * shakeAmplitude : 0;
  const shakeY = shakeAmplitude > 0.2 ? Math.cos(performance.now() * 0.11) * shakeAmplitude : 0;

  return (
    <div className="viewport-frame">
      {badges && badges.length > 0 && (
        <div className="viewport-status-banner">
          {badges.map((b) => (
            <span
              key={b.label}
              className={`badge ${b.tone && b.tone !== 'neutral' ? b.tone : ''}`}
            >
              {b.label}
            </span>
          ))}
        </div>
      )}
      <canvas
        ref={canvasRef}
        width={width}
        height={height}
        className="viewport-canvas"
        style={{
          transform:
            shakeAmplitude > 0.2 ? `translate(${shakeX.toFixed(1)}px, ${shakeY.toFixed(1)}px)` : undefined,
        }}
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
      {showControlsHint && (
        <div className="viewport-hint">
          WASD/Arrows Move · Mouse Aim · LMB Primary · RMB Secondary · Space Dash · E Interact · Q Potion
        </div>
      )}
    </div>
  );
}
