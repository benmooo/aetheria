/** Declarative UI overlay validation & HUD lowering types matching `aetheria-ui` + `aetheria-wasm`. */

export type UiWidgetKind = 'panel' | 'label' | 'bar' | 'icon' | 'button' | 'slot_grid';

export interface UiWidgetInput {
  id: string;
  kind: UiWidgetKind;
  x: number;
  y: number;
  w: number;
  h: number;
  visible?: boolean;
  enabled?: boolean;
  text?: string;
  font_size_px?: number;
  nav?: {
    up?: string;
    down?: string;
    left?: string;
    right?: string;
  };
}

export interface UiScreenValidationInput {
  screen_id?: string;
  viewport_w: number;
  viewport_h: number;
  safe_margin_px?: number;
  center_zone_pct?: number;
  max_center_occlusion_pct?: number;
  widgets: UiWidgetInput[];
}

export interface UiValidationDiagnostic {
  severity: 'error' | 'warning';
  code: string;
  widget_id?: string;
  message: string;
}

export interface UiValidationReport {
  ok: boolean;
  screen_id: string;
  center_occlusion_pct: number;
  center_safe_zone: { x: number; y: number; w: number; h: number };
  out_of_bounds_widgets: string[];
  clipped_text_widgets: string[];
  overlapping_button_pairs: Array<[string, string]>;
  diagnostics: UiValidationDiagnostic[];
}

export interface AudioInspectDiagnostic {
  severity: 'error' | 'warning';
  code: string;
  message: string;
}

export interface AudioInspectReport {
  ok: boolean;
  cue_count: number;
  bgm_count: number;
  bus_gains: {
    master: number;
    bgm: number;
    sfx: number;
    ui: number;
  };
  diagnostics: AudioInspectDiagnostic[];
}

export interface HudOverlayPrimitive {
  kind: 'panel' | 'bar' | 'label';
  x: number;
  y: number;
  w: number;
  h: number;
  fill_rgba?: [number, number, number, number];
  fg_rgba?: [number, number, number, number];
  ratio?: number;
  text?: string;
}

export interface HudOverlayPayload {
  viewport_w: number;
  viewport_h: number;
  primitives: HudOverlayPrimitive[];
}

/** Builds a minimal non-occluding top-left HUD overlay for live player verification. */
export function buildDefaultHudOverlay(
  viewportW: number,
  viewportH: number,
  hpBp: number,
  maxHpBp: number,
  tick: number,
): HudOverlayPayload {
  const ratio = maxHpBp > 0 ? Math.min(1, Math.max(0, hpBp / maxHpBp)) : 0;
  return {
    viewport_w: viewportW,
    viewport_h: viewportH,
    primitives: [
      {
        kind: 'panel',
        x: 8,
        y: 8,
        w: 132,
        h: 28,
        fill_rgba: [15, 23, 42, 210],
      },
      {
        kind: 'bar',
        x: 14,
        y: 14,
        w: 120,
        h: 8,
        fill_rgba: [30, 41, 59, 255],
        fg_rgba: [239, 68, 68, 255],
        ratio,
      },
      {
        kind: 'label',
        x: 14,
        y: 25,
        w: 120,
        h: 8,
        fg_rgba: [226, 232, 240, 255],
        text: `T:${tick} HP:${Math.round(ratio * 100)}%`,
      },
    ],
  };
}
