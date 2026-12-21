import type { KnobDescriptor } from '../engine/types';

export interface KnobDrawerProps {
  knobs: KnobDescriptor[];
  onPatch: (knob: KnobDescriptor, value: number) => void;
  onResetAll: () => void;
  disabled?: boolean;
  title?: string;
}

export function KnobDrawer({
  knobs,
  onPatch,
  onResetAll,
  disabled,
  title = 'Parameter Knobs',
}: KnobDrawerProps) {
  return (
    <aside className="knob-drawer">
      <div className="drawer-header">
        <span>{title}</span>
        <button type="button" className="btn" onClick={onResetAll} disabled={disabled}>
          Reset
        </button>
      </div>
      <div className="drawer-scroll">
        {knobs.length === 0 ? (
          <div style={{ color: 'var(--text-dim)', fontFamily: 'var(--mono)', fontSize: 11 }}>
            No tuning knobs exposed in current mode.
          </div>
        ) : (
          knobs.map((knob) => {
            const base = knob.baseline ?? knob.value;
            const delta = knob.value - base;
            const hasDelta = Math.abs(delta) > 1e-6;
            const min = knob.min ?? Math.min(0, base);
            const max = knob.max ?? Math.max(base * 3, base + 20, 100);
            const step = knob.step ?? (Number.isInteger(base) ? 1 : 0.5);
            const key = `${knob.scope}:${knob.id}:${knob.field}`;

            return (
              <div className="knob-card" key={key}>
                <div className="knob-row">
                  <div>
                    <div className="knob-scope">
                      {knob.scope}.{knob.id}
                    </div>
                    <div className="knob-label">{knob.field}</div>
                  </div>
                  <div style={{ display: 'flex', alignItems: 'center', gap: 4 }}>
                    {hasDelta && (
                      <span className={`badge ${delta > 0 ? 'warn' : 'ok'}`}>
                        {delta > 0 ? `+${roundDelta(delta)}` : roundDelta(delta)}
                      </span>
                    )}
                    <input
                      type="number"
                      className="input"
                      style={{ width: 68, textAlign: 'right' }}
                      value={knob.value}
                      step={step}
                      disabled={disabled}
                      onChange={(e) => {
                        const next = Number(e.target.value);
                        if (Number.isFinite(next)) {
                          onPatch(knob, next);
                        }
                      }}
                    />
                  </div>
                </div>
                <input
                  type="range"
                  className="timeline-slider"
                  min={min}
                  max={max}
                  step={step}
                  value={Math.min(max, Math.max(min, knob.value))}
                  disabled={disabled}
                  onChange={(e) => onPatch(knob, Number(e.target.value))}
                />
              </div>
            );
          })
        )}
      </div>
    </aside>
  );
}

function roundDelta(n: number): string {
  return Number.isInteger(n) ? String(n) : n.toFixed(1);
}
