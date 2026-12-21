import { LAYER_TOGGLES, LayerMask } from '../engine/types';

export interface OverlayControlsProps {
  layerMask: number;
  onChange: (mask: number) => void;
}

export function OverlayControls({ layerMask, onChange }: OverlayControlsProps) {
  const toggleBit = (bit: number) => {
    onChange(layerMask ^ bit);
  };

  return (
    <div className="overlay-bar">
      {LAYER_TOGGLES.map((layer) => {
        const active = (layerMask & layer.bit) === layer.bit;
        return (
          <button
            key={layer.key}
            type="button"
            className={`layer-chip ${active ? 'active' : ''}`}
            onClick={() => toggleBit(layer.bit)}
          >
            <span
              className="layer-dot"
              style={{
                background: layer.swatch,
                opacity: active ? 1 : 0.28,
              }}
            />
            {layer.label}
          </button>
        );
      })}
      <div style={{ marginLeft: 'auto', display: 'flex', gap: 4 }}>
        <button
          type="button"
          className="btn"
          onClick={() => onChange(LayerMask.CLEAN)}
        >
          Clean
        </button>
        <button
          type="button"
          className="btn"
          onClick={() => onChange(LayerMask.DEFAULT_DEBUG)}
        >
          Combat Debug
        </button>
        <button
          type="button"
          className="btn"
          onClick={() => onChange(LayerMask.ALL)}
        >
          All
        </button>
      </div>
    </div>
  );
}
