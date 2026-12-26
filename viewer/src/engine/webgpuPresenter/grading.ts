/**
 * Deterministic color grading and screen transition math mirroring
 * `crates/aetheria-render/src/grading.rs` for CPU/WebGPU parity.
 */

export type ScreenTransitionKind = 'fade' | 'wipe_left' | 'wipe_right' | 'iris';

export interface ColorGradingConfig {
  exposure_ev: number;
  contrast: number;
  saturation: number;
  tint_rgb: [number, number, number];
  vignette_strength: number;
  chromatic_aberration: number;
}

export interface ScreenTransition {
  kind: ScreenTransitionKind;
  progress: number;
  color_rgba: [number, number, number, number];
}

export const DEFAULT_COLOR_GRADING: Readonly<ColorGradingConfig> = {
  exposure_ev: 0.0,
  contrast: 1.0,
  saturation: 1.0,
  tint_rgb: [1.0, 1.0, 1.0],
  vignette_strength: 0.0,
  chromatic_aberration: 0.0,
};

const MIN_EXPOSURE_EV = -8.0;
const MAX_EXPOSURE_EV = 8.0;
const MIN_CONTRAST = 0.0;
const MAX_CONTRAST = 4.0;
const MIN_SATURATION = 0.0;
const MAX_SATURATION = 4.0;
const MIN_TINT = 0.0;
const MAX_TINT = 4.0;
const MAX_CHROMATIC_ABERRATION = 0.1;
const LUMA_R = 0.2126;
const LUMA_G = 0.7152;
const LUMA_B = 0.0722;
const TRANSITION_EDGE_SOFTNESS = 0.04;
const IRIS_MAX_RADIUS = Math.SQRT1_2;

function canonicalizeZero(x: number): number {
  return x === 0 ? 0 : x;
}

function clamp(x: number, min: number, max: number): number {
  return x < min ? min : x > max ? max : x;
}

function sanitizeClamped(value: number, fallback: number, min: number, max: number): number {
  if (Number.isFinite(value)) {
    return canonicalizeZero(clamp(value, min, max));
  }
  return fallback;
}

function sanitizeUnit(value: number, fallback: number): number {
  return sanitizeClamped(value, fallback, 0.0, 1.0);
}

function smoothstep(edge0: number, edge1: number, x: number): number {
  const denom = edge1 - edge0;
  if (Math.abs(denom) <= 1.1920929e-7) {
    return x >= edge1 ? 1.0 : 0.0;
  }
  const t = clamp((x - edge0) / denom, 0.0, 1.0);
  return t * t * (3.0 - 2.0 * t);
}

/** Returns a sanitized copy with non-finite fields replaced by defaults and values clamped. */
export function sanitizeColorGrading(config: Partial<ColorGradingConfig>): ColorGradingConfig {
  const tint = config.tint_rgb ?? DEFAULT_COLOR_GRADING.tint_rgb;
  return {
    exposure_ev: sanitizeClamped(
      config.exposure_ev ?? DEFAULT_COLOR_GRADING.exposure_ev,
      DEFAULT_COLOR_GRADING.exposure_ev,
      MIN_EXPOSURE_EV,
      MAX_EXPOSURE_EV,
    ),
    contrast: sanitizeClamped(
      config.contrast ?? DEFAULT_COLOR_GRADING.contrast,
      DEFAULT_COLOR_GRADING.contrast,
      MIN_CONTRAST,
      MAX_CONTRAST,
    ),
    saturation: sanitizeClamped(
      config.saturation ?? DEFAULT_COLOR_GRADING.saturation,
      DEFAULT_COLOR_GRADING.saturation,
      MIN_SATURATION,
      MAX_SATURATION,
    ),
    tint_rgb: [
      sanitizeClamped(tint[0], DEFAULT_COLOR_GRADING.tint_rgb[0], MIN_TINT, MAX_TINT),
      sanitizeClamped(tint[1], DEFAULT_COLOR_GRADING.tint_rgb[1], MIN_TINT, MAX_TINT),
      sanitizeClamped(tint[2], DEFAULT_COLOR_GRADING.tint_rgb[2], MIN_TINT, MAX_TINT),
    ],
    vignette_strength: sanitizeUnit(
      config.vignette_strength ?? DEFAULT_COLOR_GRADING.vignette_strength,
      DEFAULT_COLOR_GRADING.vignette_strength,
    ),
    chromatic_aberration: sanitizeClamped(
      config.chromatic_aberration ?? DEFAULT_COLOR_GRADING.chromatic_aberration,
      DEFAULT_COLOR_GRADING.chromatic_aberration,
      0.0,
      MAX_CHROMATIC_ABERRATION,
    ),
  };
}

/** Applies exposure, tint, contrast, and saturation to a linear RGB triplet, clamped to `[0, 1]`. */
export function applyColorGradingRgb(
  config: ColorGradingConfig,
  rgb: readonly [number, number, number],
): [number, number, number] {
  const cfg = sanitizeColorGrading(config);
  const exposureScale = Math.pow(2.0, cfg.exposure_ev);

  let r = Number.isFinite(rgb[0]) ? Math.max(0.0, rgb[0]) : 0.0;
  let g = Number.isFinite(rgb[1]) ? Math.max(0.0, rgb[1]) : 0.0;
  let b = Number.isFinite(rgb[2]) ? Math.max(0.0, rgb[2]) : 0.0;

  r = r * exposureScale * cfg.tint_rgb[0];
  g = g * exposureScale * cfg.tint_rgb[1];
  b = b * exposureScale * cfg.tint_rgb[2];

  r = (r - 0.5) * cfg.contrast + 0.5;
  g = (g - 0.5) * cfg.contrast + 0.5;
  b = (b - 0.5) * cfg.contrast + 0.5;

  const luma = LUMA_R * r + LUMA_G * g + LUMA_B * b;
  r = luma + (r - luma) * cfg.saturation;
  g = luma + (g - luma) * cfg.saturation;
  b = luma + (b - luma) * cfg.saturation;

  return [
    canonicalizeZero(clamp(r, 0.0, 1.0)),
    canonicalizeZero(clamp(g, 0.0, 1.0)),
    canonicalizeZero(clamp(b, 0.0, 1.0)),
  ];
}

/** Evaluates screen transition overlay alpha coverage in `[0, 1]` at normalized viewport `(u, v)`. */
export function evaluateScreenTransitionAlpha(
  transition: ScreenTransition,
  u: number,
  v: number,
): number {
  const p = sanitizeUnit(transition.progress, 0.0);
  const baseAlpha = sanitizeUnit(transition.color_rgba[3], 1.0);
  if (p <= 0.0 || baseAlpha <= 0.0) {
    return 0.0;
  }
  if (p >= 1.0) {
    return baseAlpha;
  }

  const cu = sanitizeUnit(u, 0.0);
  const cv = sanitizeUnit(v, 0.0);
  let coverage = 0.0;
  switch (transition.kind) {
    case 'fade':
      coverage = p;
      break;
    case 'wipe_left': {
      const edge = p * (1.0 + TRANSITION_EDGE_SOFTNESS);
      coverage = 1.0 - smoothstep(edge - TRANSITION_EDGE_SOFTNESS, edge, cu);
      break;
    }
    case 'wipe_right': {
      const edge = p * (1.0 + TRANSITION_EDGE_SOFTNESS);
      coverage = 1.0 - smoothstep(edge - TRANSITION_EDGE_SOFTNESS, edge, 1.0 - cu);
      break;
    }
    case 'iris': {
      const dist = Math.hypot(cu - 0.5, cv - 0.5);
      const radius = (1.0 - p) * IRIS_MAX_RADIUS;
      coverage = smoothstep(
        radius - TRANSITION_EDGE_SOFTNESS,
        radius + TRANSITION_EDGE_SOFTNESS,
        dist,
      );
      break;
    }
  }

  return canonicalizeZero(clamp(coverage * baseAlpha, 0.0, 1.0));
}
