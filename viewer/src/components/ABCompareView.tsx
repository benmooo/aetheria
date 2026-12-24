import type { FeelDeltaSummary, FeelReport } from '../engine/types';
import { ViewportCanvas } from './ViewportCanvas';

export const PACING_WINDOW_TICKS = 600;

export interface VariantViewState {
  label: string;
  rgba: Uint8Array | null;
  tick: number;
  hash: string;
  hpBp: number;
  maxHpBp: number;
  entityCount: number;
  violationCount: number;
  feel?: FeelReport | null;
}

export interface ABCompareViewProps {
  width: number;
  height: number;
  variantA: VariantViewState;
  variantB: VariantViewState;
  summary: string;
  feelA?: FeelReport | null;
  feelB?: FeelReport | null;
}

export type FeelBadgeTone = 'ok' | 'warn' | 'danger' | 'neutral';

export interface PacingCurveGeometry {
  width: number;
  height: number;
  plotX: number;
  plotY: number;
  plotW: number;
  plotH: number;
  bucketCount: number;
  maxIntensity: number;
  pointsA: string;
  pointsB: string;
  areaB: string;
  yTicks: Array<{ value: number; y: number }>;
  xTicks: Array<{ tick: number; x: number }>;
}

function finiteOrZero(value: number): number {
  return Number.isFinite(value) ? value : 0;
}

function meanOf(series: readonly number[]): number {
  if (series.length === 0) return 0;
  let total = 0;
  for (const v of series) total += finiteOrZero(v);
  return total / series.length;
}

function maxOf(series: readonly number[]): number {
  let max = 0;
  for (const v of series) {
    const f = finiteOrZero(v);
    if (f > max) max = f;
  }
  return max;
}

/** Computes numeric Variant B - Variant A deltas across all ADR-0011 §4 `FeelReport` fields. */
export function computeFeelDeltas(feelA: FeelReport, feelB: FeelReport): FeelDeltaSummary {
  return {
    input_to_cue_latency_ticks:
      finiteOrZero(feelB.input_to_cue_latency_ticks) -
      finiteOrZero(feelA.input_to_cue_latency_ticks),
    ttk_p25_ticks:
      finiteOrZero(feelB.ttk_distribution_ticks.p25) -
      finiteOrZero(feelA.ttk_distribution_ticks.p25),
    ttk_p50_ticks:
      finiteOrZero(feelB.ttk_distribution_ticks.p50) -
      finiteOrZero(feelA.ttk_distribution_ticks.p50),
    ttk_p90_ticks:
      finiteOrZero(feelB.ttk_distribution_ticks.p90) -
      finiteOrZero(feelA.ttk_distribution_ticks.p90),
    hitstop_shake_density:
      finiteOrZero(feelB.hitstop_shake_density) - finiteOrZero(feelA.hitstop_shake_density),
    movement_coverage_pct:
      finiteOrZero(feelB.movement_coverage_pct) - finiteOrZero(feelA.movement_coverage_pct),
    stuck_time_ratio:
      finiteOrZero(feelB.stuck_time_ratio) - finiteOrZero(feelA.stuck_time_ratio),
    contrast_score_wcag:
      finiteOrZero(feelB.contrast_score_wcag) - finiteOrZero(feelA.contrast_score_wcag),
    pacing_peak_a: maxOf(feelA.pacing_intensity_curve),
    pacing_peak_b: maxOf(feelB.pacing_intensity_curve),
    pacing_mean_a: meanOf(feelA.pacing_intensity_curve),
    pacing_mean_b: meanOf(feelB.pacing_intensity_curve),
  };
}

/** Formats a signed metric delta with fixed precision and optional unit suffix. */
export function formatFeelDelta(delta: number, decimals = 2, suffix = ''): string {
  const clean = Math.abs(finiteOrZero(delta)) < 1e-9 ? 0 : finiteOrZero(delta);
  const abs = Math.abs(clean).toFixed(decimals);
  const sign = clean > 0 ? '+' : clean < 0 ? '-' : '±';
  return `${sign}${abs}${suffix}`;
}

/** Classifies a `FeelReport` metric delta against ADR-0011 §4 healthy-band guidance. */
export function evaluateFeelDeltaTone(
  metric:
    | 'input_to_cue_latency_ticks'
    | 'ttk_distribution_ticks'
    | 'hitstop_shake_density'
    | 'movement_coverage_pct'
    | 'stuck_time_ratio'
    | 'contrast_score_wcag',
  valueB: number,
  delta: number,
): FeelBadgeTone {
  switch (metric) {
    case 'input_to_cue_latency_ticks':
      if (valueB > 4) return 'danger';
      if (valueB > 2) return 'warn';
      if (delta < 0) return 'ok';
      return delta > 0 ? 'warn' : 'ok';
    case 'stuck_time_ratio':
      if (valueB > 0.15) return 'danger';
      if (valueB > 0.05) return 'warn';
      if (delta > 0.01) return 'warn';
      return 'ok';
    case 'movement_coverage_pct':
      if (valueB < 30) return 'danger';
      if (valueB < 60) return 'warn';
      if (delta < -5) return 'warn';
      return 'ok';
    case 'contrast_score_wcag':
      if (valueB < 3.0) return 'danger';
      if (valueB < 4.5) return 'warn';
      return 'ok';
    case 'hitstop_shake_density':
      return valueB <= 0 ? 'warn' : 'neutral';
    case 'ttk_distribution_ticks':
      return 'neutral';
  }
}

/** Projects two rolling 600-tick `pacing_intensity_curve` series into SVG polyline coordinates. */
export function buildPacingCurveGeometry(
  curveA: readonly number[],
  curveB: readonly number[],
  width = 560,
  height = 96,
): PacingCurveGeometry {
  const padLeft = 36;
  const padRight = 12;
  const padTop = 10;
  const padBottom = 20;
  const plotW = Math.max(1, width - padLeft - padRight);
  const plotH = Math.max(1, height - padTop - padBottom);
  const bucketCount = Math.max(curveA.length, curveB.length);
  const rawMax = Math.max(maxOf(curveA), maxOf(curveB));
  const maxIntensity = rawMax > 0 ? rawMax : 1;

  const toPoints = (series: readonly number[]): string => {
    if (series.length === 0) return '';
    if (series.length === 1) {
      const y = padTop + plotH - (Math.max(0, finiteOrZero(series[0])) / maxIntensity) * plotH;
      const ys = y.toFixed(1);
      return `${padLeft.toFixed(1)},${ys} ${(padLeft + plotW).toFixed(1)},${ys}`;
    }
    const denom = Math.max(1, bucketCount - 1);
    return series
      .map((val, idx) => {
        const clamped = Math.max(0, finiteOrZero(val));
        const x = padLeft + (idx / denom) * plotW;
        const y = padTop + plotH - (clamped / maxIntensity) * plotH;
        return `${x.toFixed(1)},${y.toFixed(1)}`;
      })
      .join(' ');
  };

  const pointsA = toPoints(curveA);
  const pointsB = toPoints(curveB);
  let areaB = '';
  if (curveB.length > 0) {
    const baselineY = (padTop + plotH).toFixed(1);
    const firstX = padLeft.toFixed(1);
    const lastIdx = curveB.length === 1 ? 1 : curveB.length - 1;
    const denom = Math.max(1, bucketCount - 1);
    const lastX = (curveB.length === 1 ? padLeft + plotW : padLeft + (lastIdx / denom) * plotW).toFixed(
      1,
    );
    areaB = `M ${firstX},${baselineY} L ${pointsB.replace(/ /g, ' L ')} L ${lastX},${baselineY} Z`;
  }

  const yDecimals = maxIntensity < 1 ? 2 : 1;
  const yTicks = [0, 0.5, 1].map((frac) => ({
    value: Number((maxIntensity * frac).toFixed(yDecimals)),
    y: Number((padTop + plotH - frac * plotH).toFixed(1)),
  }));

  const xTicks: Array<{ tick: number; x: number }> = [];
  if (bucketCount <= 1) {
    xTicks.push({ tick: 0, x: padLeft });
    xTicks.push({ tick: PACING_WINDOW_TICKS, x: padLeft + plotW });
  } else {
    const midIdx = Math.floor((bucketCount - 1) / 2);
    const indices = Array.from(new Set([0, midIdx, bucketCount - 1]));
    for (const idx of indices) {
      xTicks.push({
        tick: idx * PACING_WINDOW_TICKS,
        x: Number((padLeft + (idx / (bucketCount - 1)) * plotW).toFixed(1)),
      });
    }
  }

  return {
    width,
    height,
    plotX: padLeft,
    plotY: padTop,
    plotW,
    plotH,
    bucketCount,
    maxIntensity,
    pointsA,
    pointsB,
    areaB,
    yTicks,
    xTicks,
  };
}

function PacingIntensityChart({
  curveA,
  curveB,
  labelA,
  labelB,
}: {
  curveA: readonly number[];
  curveB: readonly number[];
  labelA: string;
  labelB: string;
}) {
  const geom = buildPacingCurveGeometry(curveA, curveB);
  const hasData = curveA.length > 0 || curveB.length > 0;

  return (
    <div
      style={{
        display: 'flex',
        flexDirection: 'column',
        gap: 4,
        minWidth: 260,
        flex: '1 1 320px',
      }}
    >
      <div
        style={{
          display: 'flex',
          alignItems: 'center',
          justifyContent: 'space-between',
          fontSize: 10,
          fontFamily: 'var(--mono)',
          color: 'var(--text-muted)',
        }}
      >
        <span>Pacing Intensity (rolling {PACING_WINDOW_TICKS}-tick window)</span>
        <span style={{ display: 'inline-flex', gap: 10 }}>
          <span style={{ color: 'var(--accent)' }}>-- {labelA}</span>
          <span style={{ color: 'var(--warn)' }}>— {labelB}</span>
        </span>
      </div>

      {hasData ? (
        <svg
          role="img"
          aria-label="Rolling 600-tick pacing intensity curve"
          viewBox={`0 0 ${geom.width} ${geom.height}`}
          preserveAspectRatio="none"
          style={{
            width: '100%',
            height: 92,
            background: 'var(--bg-root)',
            border: '1px solid var(--border)',
            borderRadius: 5,
            display: 'block',
          }}
        >
          {geom.yTicks.map((t, idx) => (
            <g key={`y-${idx}`}>
              <line
                x1={geom.plotX}
                y1={t.y}
                x2={geom.plotX + geom.plotW}
                y2={t.y}
                stroke="rgba(148, 163, 184, 0.14)"
                strokeWidth="1"
              />
              <text
                x={geom.plotX - 5}
                y={t.y + 3}
                textAnchor="end"
                fill="#64748b"
                fontSize="9"
                fontFamily="ui-monospace, Menlo, monospace"
              >
                {t.value}
              </text>
            </g>
          ))}

          {geom.xTicks.map((t) => (
            <text
              key={`x-${t.tick}`}
              x={t.x}
              y={geom.height - 5}
              textAnchor={
                t.x <= geom.plotX + 2
                  ? 'start'
                  : t.x >= geom.plotX + geom.plotW - 2
                    ? 'end'
                    : 'middle'
              }
              fill="#64748b"
              fontSize="9"
              fontFamily="ui-monospace, Menlo, monospace"
            >
              t={t.tick}
            </text>
          ))}

          {geom.areaB && <path d={geom.areaB} fill="rgba(250, 204, 21, 0.12)" />}
          {geom.pointsA && (
            <polyline
              points={geom.pointsA}
              fill="none"
              stroke="#38bdf8"
              strokeWidth="1.75"
              strokeDasharray="4 2"
            />
          )}
          {geom.pointsB && (
            <polyline points={geom.pointsB} fill="none" stroke="#facc15" strokeWidth="1.75" />
          )}
        </svg>
      ) : (
        <div
          style={{
            padding: '10px 8px',
            borderRadius: 5,
            border: '1px solid var(--border)',
            background: 'var(--bg-root)',
            fontFamily: 'var(--mono)',
            fontSize: 10,
            color: 'var(--text-dim)',
          }}
        >
          No pacing intensity samples recorded.
        </div>
      )}
    </div>
  );
}

function FeelDeltaPanel({
  feelA,
  feelB,
  labelA,
  labelB,
}: {
  feelA: FeelReport;
  feelB: FeelReport;
  labelA: string;
  labelB: string;
}) {
  const deltas = computeFeelDeltas(feelA, feelB);

  const rows: Array<{
    key: string;
    label: string;
    valA: string;
    valB: string;
    deltaLabel: string;
    tone: FeelBadgeTone;
  }> = [
    {
      key: 'input_to_cue_latency_ticks',
      label: 'input_to_cue_latency_ticks',
      valA: `${feelA.input_to_cue_latency_ticks.toFixed(1)}t`,
      valB: `${feelB.input_to_cue_latency_ticks.toFixed(1)}t`,
      deltaLabel: formatFeelDelta(deltas.input_to_cue_latency_ticks, 1, 't'),
      tone: evaluateFeelDeltaTone(
        'input_to_cue_latency_ticks',
        feelB.input_to_cue_latency_ticks,
        deltas.input_to_cue_latency_ticks,
      ),
    },
    {
      key: 'ttk_distribution_ticks',
      label: 'ttk_distribution_ticks',
      valA: `${feelA.ttk_distribution_ticks.p25}/${feelA.ttk_distribution_ticks.p50}/${feelA.ttk_distribution_ticks.p90}t`,
      valB: `${feelB.ttk_distribution_ticks.p25}/${feelB.ttk_distribution_ticks.p50}/${feelB.ttk_distribution_ticks.p90}t`,
      deltaLabel: `${formatFeelDelta(deltas.ttk_p25_ticks, 0)}/${formatFeelDelta(deltas.ttk_p50_ticks, 0)}/${formatFeelDelta(deltas.ttk_p90_ticks, 0)}t`,
      tone: evaluateFeelDeltaTone(
        'ttk_distribution_ticks',
        feelB.ttk_distribution_ticks.p50,
        deltas.ttk_p50_ticks,
      ),
    },
    {
      key: 'hitstop_shake_density',
      label: 'hitstop_shake_density',
      valA: feelA.hitstop_shake_density.toFixed(2),
      valB: feelB.hitstop_shake_density.toFixed(2),
      deltaLabel: formatFeelDelta(deltas.hitstop_shake_density, 2),
      tone: evaluateFeelDeltaTone(
        'hitstop_shake_density',
        feelB.hitstop_shake_density,
        deltas.hitstop_shake_density,
      ),
    },
    {
      key: 'movement_coverage_pct',
      label: 'movement_coverage_pct',
      valA: `${feelA.movement_coverage_pct.toFixed(1)}%`,
      valB: `${feelB.movement_coverage_pct.toFixed(1)}%`,
      deltaLabel: formatFeelDelta(deltas.movement_coverage_pct, 1, '%'),
      tone: evaluateFeelDeltaTone(
        'movement_coverage_pct',
        feelB.movement_coverage_pct,
        deltas.movement_coverage_pct,
      ),
    },
    {
      key: 'stuck_time_ratio',
      label: 'stuck_time_ratio',
      valA: feelA.stuck_time_ratio.toFixed(3),
      valB: feelB.stuck_time_ratio.toFixed(3),
      deltaLabel: formatFeelDelta(deltas.stuck_time_ratio, 3),
      tone: evaluateFeelDeltaTone(
        'stuck_time_ratio',
        feelB.stuck_time_ratio,
        deltas.stuck_time_ratio,
      ),
    },
    {
      key: 'contrast_score_wcag',
      label: 'contrast_score_wcag',
      valA: `${feelA.contrast_score_wcag.toFixed(2)}:1`,
      valB: `${feelB.contrast_score_wcag.toFixed(2)}:1`,
      deltaLabel: formatFeelDelta(deltas.contrast_score_wcag, 2, ':1'),
      tone: evaluateFeelDeltaTone(
        'contrast_score_wcag',
        feelB.contrast_score_wcag,
        deltas.contrast_score_wcag,
      ),
    },
  ];

  return (
    <div
      style={{
        display: 'flex',
        flexWrap: 'wrap',
        gap: 10,
        padding: '8px 10px',
        background: 'var(--bg-elevated)',
        border: '1px solid var(--border)',
        borderRadius: 6,
      }}
    >
      <div style={{ flex: '1 1 360px', minWidth: 280 }}>
        <table className="bench-table" aria-label="FeelReport deltas">
          <thead>
            <tr>
              <th>Feel Metric</th>
              <th style={{ color: 'var(--accent)' }}>A</th>
              <th style={{ color: 'var(--warn)' }}>B</th>
              <th>Δ (B−A)</th>
            </tr>
          </thead>
          <tbody>
            {rows.map((row) => (
              <tr key={row.key}>
                <td>{row.label}</td>
                <td>{row.valA}</td>
                <td>{row.valB}</td>
                <td>
                  <span
                    className={`badge ${row.tone === 'neutral' ? '' : row.tone}`}
                    style={{ padding: '1px 5px', fontSize: 10 }}
                  >
                    {row.deltaLabel}
                  </span>
                </td>
              </tr>
            ))}
          </tbody>
        </table>
      </div>

      <PacingIntensityChart
        curveA={feelA.pacing_intensity_curve}
        curveB={feelB.pacing_intensity_curve}
        labelA={labelA}
        labelB={labelB}
      />
    </div>
  );
}

export function ABCompareView({
  width,
  height,
  variantA,
  variantB,
  summary,
  feelA,
  feelB,
}: ABCompareViewProps) {
  const hpDelta = variantB.hpBp - variantA.hpBp;
  const entDelta = variantB.entityCount - variantA.entityCount;
  const violDelta = variantB.violationCount - variantA.violationCount;
  const identical = variantA.hash && variantA.hash === variantB.hash;
  const resolvedFeelA = feelA ?? variantA.feel ?? null;
  const resolvedFeelB = feelB ?? variantB.feel ?? null;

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
        <div style={{ display: 'flex', gap: 6, flexWrap: 'wrap' }}>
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

      {resolvedFeelA && resolvedFeelB && (
        <FeelDeltaPanel
          feelA={resolvedFeelA}
          feelB={resolvedFeelB}
          labelA={variantA.label}
          labelB={variantB.label}
        />
      )}
    </div>
  );
}
