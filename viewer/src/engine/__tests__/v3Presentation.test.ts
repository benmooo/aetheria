import { describe, expect, test } from 'bun:test';
import {
  DEFAULT_COLOR_GRADING,
  applyColorGradingRgb,
  evaluateScreenTransitionAlpha,
  sanitizeColorGrading,
  type ColorGradingConfig,
  type ScreenTransition,
} from '../webgpuPresenter/types';

describe('Spin 9 Pillar 3 color grading & screen transition parity', () => {
  test('identity default grading and safe sanitization match Rust', () => {
    const sample = [0.25, 0.5, 0.75] as const;
    expect(applyColorGradingRgb(DEFAULT_COLOR_GRADING, sample)).toEqual([0.25, 0.5, 0.75]);

    const clean = sanitizeColorGrading({
      exposure_ev: Number.NaN,
      contrast: 99.0,
      saturation: -3.0,
      tint_rgb: [Number.POSITIVE_INFINITY, -1.0, 10.0],
      vignette_strength: 2.0,
      chromatic_aberration: 1.0,
    });
    expect(clean).toEqual({
      exposure_ev: 0.0,
      contrast: 4.0,
      saturation: 0.0,
      tint_rgb: [1.0, 0.0, 4.0],
      vignette_strength: 1.0,
      chromatic_aberration: 0.1,
    });
  });

  test('applyColorGradingRgb matches Rust parity vector within 1e-5', () => {
    const cfg: ColorGradingConfig = {
      exposure_ev: 1.0,
      contrast: 1.2,
      saturation: 0.5,
      tint_rgb: [1.0, 0.9, 0.8],
      vignette_strength: 0.25,
      chromatic_aberration: 0.005,
    };
    const out = applyColorGradingRgb(cfg, [0.2, 0.3, 0.4]);
    const expected = [0.4504736, 0.5344736, 0.5944736];
    for (let i = 0; i < 3; i += 1) {
      expect(Math.abs(out[i]! - expected[i]!)).toBeLessThan(1e-5);
    }

    const mono = applyColorGradingRgb(
      { ...DEFAULT_COLOR_GRADING, saturation: 0.0 },
      [0.8, 0.4, 0.2],
    );
    expect(Math.abs(mono[0] - mono[1])).toBeLessThan(1e-6);
    expect(Math.abs(mono[1] - mono[2])).toBeLessThan(1e-6);
  });

  test('evaluateScreenTransitionAlpha matches Rust for fade, wipes, and iris', () => {
    const fade: ScreenTransition = { kind: 'fade', progress: 0.5, color_rgba: [0, 0, 0, 0.8] };
    expect(evaluateScreenTransitionAlpha(fade, 0.25, 0.75)).toBeCloseTo(0.4, 6);

    const wipeL: ScreenTransition = {
      kind: 'wipe_left',
      progress: 0.5,
      color_rgba: [0, 0, 0, 1.0],
    };
    expect(evaluateScreenTransitionAlpha(wipeL, 0.0, 0.5)).toBeCloseTo(1.0, 6);
    expect(evaluateScreenTransitionAlpha(wipeL, 0.5, 0.5)).toBeCloseTo(0.5, 6);
    expect(evaluateScreenTransitionAlpha(wipeL, 1.0, 0.5)).toBeCloseTo(0.0, 6);

    const wipeR: ScreenTransition = {
      kind: 'wipe_right',
      progress: 0.5,
      color_rgba: [0, 0, 0, 1.0],
    };
    expect(evaluateScreenTransitionAlpha(wipeR, 0.0, 0.5)).toBeCloseTo(0.0, 6);
    expect(evaluateScreenTransitionAlpha(wipeR, 0.5, 0.5)).toBeCloseTo(0.5, 6);
    expect(evaluateScreenTransitionAlpha(wipeR, 1.0, 0.5)).toBeCloseTo(1.0, 6);

    const iris: ScreenTransition = { kind: 'iris', progress: 0.5, color_rgba: [0, 0, 0, 1.0] };
    expect(evaluateScreenTransitionAlpha(iris, 0.5, 0.5)).toBeCloseTo(0.0, 6);
    expect(evaluateScreenTransitionAlpha(iris, 0.0, 0.0)).toBeCloseTo(1.0, 6);
    expect(evaluateScreenTransitionAlpha(iris, 1.0, 1.0)).toBeCloseTo(1.0, 6);

    expect(
      evaluateScreenTransitionAlpha({ kind: 'iris', progress: 1.5, color_rgba: [0, 0, 0, 1] }, 0.5, 0.5),
    ).toBe(1.0);
    expect(
      evaluateScreenTransitionAlpha({ kind: 'iris', progress: -0.5, color_rgba: [0, 0, 0, 1] }, 0, 0),
    ).toBe(0.0);
  });
});
