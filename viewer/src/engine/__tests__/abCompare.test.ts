import { describe, expect, test } from 'bun:test';
import { createElement } from 'react';
import { renderToStaticMarkup } from 'react-dom/server';
import {
  ABCompareView,
  buildPacingCurveGeometry,
  computeFeelDeltas,
  evaluateFeelDeltaTone,
  formatFeelDelta,
  type VariantViewState,
} from '../../components/ABCompareView';
import type { FeelReport } from '../types';

function makeVariant(label: string, override: Partial<VariantViewState> = {}): VariantViewState {
  return {
    label,
    rgba: null,
    tick: 1200,
    hash: 'abcdef1234567890abcdef1234567890abcdef1234567890abcdef1234567890',
    hpBp: 8500,
    maxHpBp: 10000,
    entityCount: 14,
    violationCount: 0,
    ...override,
  };
}

const FEEL_A: FeelReport = {
  input_to_cue_latency_ticks: 2.0,
  ttk_distribution_ticks: { p25: 36, p50: 60, p90: 105 },
  hitstop_shake_density: 1.4,
  movement_coverage_pct: 64.5,
  stuck_time_ratio: 0.042,
  pacing_intensity_curve: [0.2, 0.7, 1.1, 0.4, 0.9],
  contrast_score_wcag: 4.8,
};

const FEEL_B: FeelReport = {
  input_to_cue_latency_ticks: 1.0,
  ttk_distribution_ticks: { p25: 30, p50: 48, p90: 90 },
  hitstop_shake_density: 2.1,
  movement_coverage_pct: 78.2,
  stuck_time_ratio: 0.018,
  pacing_intensity_curve: [0.3, 1.0, 1.6, 0.6, 1.4],
  contrast_score_wcag: 5.25,
};

describe('ABCompareView FeelReport deltas & pacing curve', () => {
  test('computeFeelDeltas computes signed Variant B - Variant A deltas accurately', () => {
    const deltas = computeFeelDeltas(FEEL_A, FEEL_B);
    expect(deltas.input_to_cue_latency_ticks).toBeCloseTo(-1.0, 5);
    expect(deltas.ttk_p25_ticks).toBe(-6);
    expect(deltas.ttk_p50_ticks).toBe(-12);
    expect(deltas.ttk_p90_ticks).toBe(-15);
    expect(deltas.hitstop_shake_density).toBeCloseTo(0.7, 5);
    expect(deltas.movement_coverage_pct).toBeCloseTo(13.7, 5);
    expect(deltas.stuck_time_ratio).toBeCloseTo(-0.024, 5);
    expect(deltas.contrast_score_wcag).toBeCloseTo(0.45, 5);
    expect(deltas.pacing_peak_a).toBeCloseTo(1.1, 5);
    expect(deltas.pacing_peak_b).toBeCloseTo(1.6, 5);
    expect(deltas.pacing_mean_a).toBeCloseTo(0.66, 5);
    expect(deltas.pacing_mean_b).toBeCloseTo(0.98, 5);
  });

  test('formatFeelDelta and evaluateFeelDeltaTone match ADR-0011 healthy bands', () => {
    expect(formatFeelDelta(-1, 1, 't')).toBe('-1.0t');
    expect(formatFeelDelta(13.7, 1, '%')).toBe('+13.7%');
    expect(formatFeelDelta(0, 2)).toBe('±0.00');
    expect(formatFeelDelta(-0.0, 3)).toBe('±0.000');

    expect(evaluateFeelDeltaTone('input_to_cue_latency_ticks', 1, -1)).toBe('ok');
    expect(evaluateFeelDeltaTone('input_to_cue_latency_ticks', 3, 1)).toBe('warn');
    expect(evaluateFeelDeltaTone('input_to_cue_latency_ticks', 5, 3)).toBe('danger');
    expect(evaluateFeelDeltaTone('contrast_score_wcag', 4.8, 0.2)).toBe('ok');
    expect(evaluateFeelDeltaTone('contrast_score_wcag', 3.4, -0.5)).toBe('warn');
    expect(evaluateFeelDeltaTone('contrast_score_wcag', 2.2, -1.0)).toBe('danger');
    expect(evaluateFeelDeltaTone('stuck_time_ratio', 0.02, -0.02)).toBe('ok');
    expect(evaluateFeelDeltaTone('stuck_time_ratio', 0.2, 0.12)).toBe('danger');
    expect(evaluateFeelDeltaTone('movement_coverage_pct', 72, 8)).toBe('ok');
    expect(evaluateFeelDeltaTone('movement_coverage_pct', 20, -15)).toBe('danger');
  });

  test('buildPacingCurveGeometry handles empty, single-point, and multi-point curves', () => {
    const empty = buildPacingCurveGeometry([], []);
    expect(empty.pointsA).toBe('');
    expect(empty.pointsB).toBe('');
    expect(empty.areaB).toBe('');
    expect(empty.maxIntensity).toBe(1);

    const single = buildPacingCurveGeometry([0.5], [1.0]);
    expect(single.pointsA.split(' ').length).toBe(2);
    expect(single.pointsB.split(' ').length).toBe(2);
    expect(single.areaB.startsWith('M ')).toBe(true);
    expect(single.xTicks.map((t) => t.tick)).toEqual([0, 600]);

    const multi = buildPacingCurveGeometry(
      FEEL_A.pacing_intensity_curve,
      FEEL_B.pacing_intensity_curve,
    );
    expect(multi.bucketCount).toBe(5);
    expect(multi.maxIntensity).toBeCloseTo(1.6, 5);
    expect(multi.pointsA.split(' ').length).toBe(5);
    expect(multi.pointsB.split(' ').length).toBe(5);
    expect(multi.xTicks.map((t) => t.tick)).toEqual([0, 1200, 2400]);
  });

  test('renders FeelReport deltas and rolling pacing intensity SVG alongside A/B metrics', () => {
    const html = renderToStaticMarkup(
      createElement(ABCompareView, {
        width: 360,
        height: 240,
        variantA: makeVariant('Variant A · Baseline', { feel: FEEL_A }),
        variantB: makeVariant('Variant B · Tuned', {
          hpBp: 9000,
          entityCount: 12,
          hash: 'fedcba0987654321fedcba0987654321fedcba0987654321fedcba0987654321',
          feel: FEEL_B,
        }),
        summary: 'Tuned pulse_carbine cooldown',
      }),
    );

    expect(html).toContain('DIVERGED');
    expect(html).toContain('+500bp');
    expect(html).toContain('input_to_cue_latency_ticks');
    expect(html).toContain('ttk_distribution_ticks');
    expect(html).toContain('hitstop_shake_density');
    expect(html).toContain('movement_coverage_pct');
    expect(html).toContain('stuck_time_ratio');
    expect(html).toContain('contrast_score_wcag');
    expect(html).toContain('-1.0t');
    expect(html).toContain('-6/-12/-15t');
    expect(html).toContain('+0.70');
    expect(html).toContain('+13.7%');
    expect(html).toContain('-0.024');
    expect(html).toContain('+0.45:1');
    expect(html).toContain('aria-label="Rolling 600-tick pacing intensity curve"');
    expect(html).toContain('<polyline');
    expect(html).toContain('t=2400');
  });

  test('omits FeelReport panel cleanly when neither feel props nor variant.feel are provided', () => {
    const html = renderToStaticMarkup(
      createElement(ABCompareView, {
        width: 360,
        height: 240,
        variantA: makeVariant('A'),
        variantB: makeVariant('B'),
        summary: 'No feel telemetry yet',
      }),
    );
    expect(html).toContain('HASH PARITY');
    expect(html).not.toContain('input_to_cue_latency_ticks');
    expect(html).not.toContain('aria-label="Rolling 600-tick pacing intensity curve"');
  });
});
