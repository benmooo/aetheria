import { describe, expect, test } from 'bun:test';
import {
  DEFAULT_COLOR_GRADING,
  POSTFX_UNIFORM_BYTES,
  POSTFX_UNIFORM_FLOATS,
  applyColorGradingRgb,
  evaluateScreenTransitionAlpha,
  sanitizeColorGrading,
  type ColorGradingConfig,
  type RenderScene,
  type ScreenTransition,
  type TileChunk,
} from '../webgpuPresenter/types';
import {
  TilemapBatcher,
  computeCameraVisibleBounds,
  cullTileChunks,
  makeRenderSortKey,
  packRenderSortKeyU64,
  packSceneBuffers,
  sort_and_batch_draws,
} from '../webgpuPresenter/packScene';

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

  test('RenderSortKey monotonic u64 packing and sort_and_batch_draws contiguous batching', () => {
    const k1 = makeRenderSortKey(-1, -100, 2, 5, 0);
    const k2 = makeRenderSortKey(0, 50, 1, 3, 0);
    const k3 = makeRenderSortKey(0, 120, 1, 3, 0);
    const k4 = makeRenderSortKey(0, 150, 1, 3, 1);

    expect(packRenderSortKeyU64(k1) < packRenderSortKeyU64(k2)).toBe(true);
    expect(packRenderSortKeyU64(k2) < packRenderSortKeyU64(k3)).toBe(true);
    expect(packRenderSortKeyU64(k3) < packRenderSortKeyU64(k4)).toBe(true);

    const { batches, report } = sort_and_batch_draws([
      { key: k4, item: 'additive_late' },
      { key: k3, item: 'alpha_b' },
      { key: k1, item: 'bg' },
      { key: k2, item: 'alpha_a' },
    ]);

    expect(report.input_count).toBe(4);
    expect(report.batch_count).toBe(3); // bg, merged [alpha_a, alpha_b], additive_late
    expect(report.state_switches_saved).toBe(1);
    expect(batches[0]?.items).toEqual(['bg']);
    expect(batches[1]?.items).toEqual(['alpha_a', 'alpha_b']);
    expect(batches[2]?.items).toEqual(['additive_late']);
  });

  test('tile_chunks camera culling and packPostFxUniforms 96-byte layout', () => {
    const chunks: TileChunk[] = [
      {
        chunk_x: 0,
        chunk_y: 0,
        chunk_cols: 4,
        chunk_rows: 4,
        tile_size: [16, 16],
        cells: [
          { col: 1, row: 1, tile_id: 10, atlas_id: 2, layer: 0, uv_rect: [0, 0, 0.25, 0.25] },
          { col: 2, row: 1, tile_id: 11, atlas_id: 2, layer: 0, uv_rect: [0.25, 0, 0.5, 0.25] },
        ],
      },
      {
        chunk_x: 20,
        chunk_y: 20,
        chunk_cols: 4,
        chunk_rows: 4,
        tile_size: [16, 16],
        cells: [
          { col: 0, row: 0, tile_id: 99, atlas_id: 2, layer: 0, uv_rect: [0, 0, 0.25, 0.25] },
        ],
      },
    ];

    const bounds = computeCameraVisibleBounds(32, 32, 160, 120, 1.0);
    expect(cullTileChunks(chunks, bounds).length).toBe(1);

    const batcher = new TilemapBatcher();
    for (const c of chunks) batcher.addChunk(c);
    expect(batcher.buildInstances(bounds).length).toBe(2);

    const scene: RenderScene = {
      version: 1,
      tick: 5,
      viewport_w: 320,
      viewport_h: 180,
      clear_color: [0, 0, 0, 1],
      camera: { x: 32, y: 32, zoom: 1.0, width: 160, height: 120 },
      parallax: [],
      instances: [
        { shape: 'rect', x: 10, y: 50, w: 8, h: 8, z: 0.2, color: [1, 1, 1, 1], layer: 2, material_id: 1, texture_id: 3 },
        { shape: 'rect', x: 10, y: 20, w: 8, h: 8, z: 0.2, color: [1, 1, 1, 1], layer: 2, material_id: 1, texture_id: 3 },
      ],
      lights: [],
      particles: [],
      postfx: {
        exposure: 1.25,
        bloom_threshold: 0.8,
        bloom_intensity: 0.35,
        bloom_radius: 1.5,
        ambient_color: [0.1, 0.1, 0.1],
        ambient_intensity: 0.5,
        vignette: 0.15,
      },
      color_grading: {
        exposure_ev: 0.5,
        contrast: 1.2,
        saturation: 0.85,
        tint_rgb: [1.1, 1.0, 0.9],
        vignette_strength: 0.3,
        chromatic_aberration: 0.02,
      },
      transition: {
        kind: 'iris',
        progress: 0.6,
        color_rgba: [0.1, 0.2, 0.3, 0.9],
      },
      tile_chunks: chunks,
    };

    const packed = packSceneBuffers(scene, 320, 180);
    expect(packed.tileInstanceCount).toBe(2);
    expect(packed.alphaCount).toBe(4); // 2 visible tiles + 2 instances (off-screen chunk culled)
    expect(packed.sortReport.state_switches_saved).toBeGreaterThanOrEqual(2);
    expect(packed.postFxUniforms.length).toBe(POSTFX_UNIFORM_FLOATS);
    expect(packed.postFxUniforms.byteLength).toBe(POSTFX_UNIFORM_BYTES);
    expect(POSTFX_UNIFORM_BYTES % 16).toBe(0);
    expect(packed.postFxUniforms[8]).toBeCloseTo(0.5, 5);
    expect(packed.postFxUniforms[9]).toBeCloseTo(1.2, 5);
    expect(packed.postFxUniforms[10]).toBeCloseTo(0.85, 5);
    expect(packed.postFxUniforms[11]).toBeCloseTo(0.3, 5);
    expect(packed.postFxUniforms[12]).toBeCloseTo(1.1, 5);
    expect(packed.postFxUniforms[14]).toBeCloseTo(0.9, 5);
    expect(packed.postFxUniforms[15]).toBeCloseTo(0.02, 5);
    expect(packed.postFxUniforms[16]).toBe(3); // iris
    expect(packed.postFxUniforms[17]).toBeCloseTo(0.6, 5);
    expect(packed.postFxUniforms[23]).toBeCloseTo(0.9, 5);
  });
});
