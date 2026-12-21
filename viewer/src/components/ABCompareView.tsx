import { ViewportCanvas } from './ViewportCanvas';

export interface VariantViewState {
  label: string;
  rgba: Uint8Array | null;
  tick: number;
  hash: string;
  hpBp: number;
  maxHpBp: number;
  entityCount: number;
  violationCount: number;
}

export interface ABCompareViewProps {
  width: number;
  height: number;
  variantA: VariantViewState;
  variantB: VariantViewState;
  summary: string;
}

export function ABCompareView({
  width,
  height,
  variantA,
  variantB,
  summary,
}: ABCompareViewProps) {
  const hpDelta = variantB.hpBp - variantA.hpBp;
  const entDelta = variantB.entityCount - variantA.entityCount;
  const violDelta = variantB.violationCount - variantA.violationCount;
  const identical = variantA.hash && variantA.hash === variantB.hash;

  return (
    <div className="ab-container">
      <div className="ab-grid">
        <div className="ab-pane">
          <div className="ab-pane-header">
            <span style={{ color: 'var(--accent)' }}>{variantA.label}</span>
            <span className="badge">
              HP {variantA.hpBp}/{variantA.maxHpBp} · E:{variantA.entityCount} ·{' '}
              {variantA.hash ? variantA.hash.slice(0, 8) : '—'}
            </span>
          </div>
          <ViewportCanvas
            width={width}
            height={height}
            rgba={variantA.rgba}
            badges={[{ label: `A · t=${variantA.tick}`, tone: 'neutral' }]}
          />
        </div>

        <div className="ab-pane">
          <div className="ab-pane-header">
            <span style={{ color: 'var(--warn)' }}>{variantB.label}</span>
            <span className="badge">
              HP {variantB.hpBp}/{variantB.maxHpBp} · E:{variantB.entityCount} ·{' '}
              {variantB.hash ? variantB.hash.slice(0, 8) : '—'}
            </span>
          </div>
          <ViewportCanvas
            width={width}
            height={height}
            rgba={variantB.rgba}
            badges={[
              {
                label: `B · t=${variantB.tick}`,
                tone: identical ? 'ok' : 'warn',
              },
            ]}
          />
        </div>
      </div>

      <div className="ab-summary">
        <span>{summary}</span>
        <div style={{ display: 'flex', gap: 6 }}>
          <span className={`badge ${identical ? 'ok' : 'warn'}`}>
            {identical ? 'HASH PARITY' : 'DIVERGED'}
          </span>
          <span className="badge">
            ΔHP {hpDelta >= 0 ? `+${hpDelta}` : hpDelta}bp
          </span>
          <span className="badge">
            ΔEntities {entDelta >= 0 ? `+${entDelta}` : entDelta}
          </span>
          <span className={`badge ${violDelta > 0 ? 'danger' : 'ok'}`}>
            ΔViolations {violDelta >= 0 ? `+${violDelta}` : violDelta}
          </span>
        </div>
      </div>
    </div>
  );
}
