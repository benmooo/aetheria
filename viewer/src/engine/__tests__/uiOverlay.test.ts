import { describe, expect, test } from 'bun:test';
import { existsSync, readFileSync } from 'node:fs';
import { resolve } from 'node:path';
import { LayerMask } from '../types';
import { buildDefaultHudOverlay } from '../uiOverlay';
import { AetheriaWasmClient } from '../wasmClient';

const RELEASE_WASM_PATH = resolve(
  import.meta.dir,
  '../../../../target/wasm32-unknown-unknown/release/aetheria_wasm.wasm',
);

describe('aetheria-wasm H4 UI/audio/HUD exports', () => {
  test('buildDefaultHudOverlay creates valid top-left primitives', () => {
    const hud = buildDefaultHudOverlay(480, 320, 750, 1000, 120);
    expect(hud.primitives.length).toBe(3);
    expect(hud.primitives[1].ratio).toBeCloseTo(0.75, 5);
    expect(hud.primitives[2].text).toContain('T:120');
  });

  test('validates UI, inspects audio table, and renders HUD frame via real WASM', async () => {
    if (!existsSync(RELEASE_WASM_PATH)) {
      return;
    }
    const client = await AetheriaWasmClient.loadFromBytes(readFileSync(RELEASE_WASM_PATH));

    const uiReport = client.validateUiJson({
      screen_id: 'hud',
      viewport_w: 480,
      viewport_h: 320,
      safe_margin_px: 8,
      center_zone_pct: 50,
      max_center_occlusion_pct: 15,
      widgets: [
        { id: 'hp', kind: 'bar', x: 12, y: 12, w: 120, h: 16 },
        { id: 'oob', kind: 'label', x: 460, y: 12, w: 40, h: 10, text: 'CLIPPED_LONG' },
        { id: 'b1', kind: 'button', x: 200, y: 120, w: 60, h: 24 },
        { id: 'b2', kind: 'button', x: 220, y: 130, w: 60, h: 24 },
      ],
    });
    expect(uiReport.ok).toBe(false);
    expect(uiReport.out_of_bounds_widgets).toEqual(['oob']);
    expect(uiReport.overlapping_button_pairs).toEqual([['b1', 'b2']]);
    expect(uiReport.center_occlusion_pct).toBeGreaterThan(0);

    const audioReport = client.inspectAudioJson({
      buses: { master_gain: 1.0, bgm_gain: 0.7, sfx_gain: 0.9, ui_gain: 0.8 },
      cue: {
        sfx_pulse_fire: {
          asset: 'pulse',
          gain: 0.6,
          pitch_jitter: 0.05,
          max_voices: 4,
          spatial_falloff_radius: 320,
        },
      },
      bgm: {
        bgm_hub: { asset: 'hub', gain: 0.5 },
      },
    });
    expect(audioReport.ok).toBe(true);
    expect(audioReport.cue_count).toBe(1);
    expect(audioReport.bgm_count).toBe(1);

    const handle = client.createWorld('floor_01_hub', 42, 0, 5);
    const hud = buildDefaultHudOverlay(128, 96, 800, 1000, 5);
    const rgba = client.renderHudFrame(handle, 128, 96, LayerMask.DEFAULT_DEBUG, hud);
    expect(rgba.byteLength).toBe(128 * 96 * 4);
    client.destroyWorld(handle);
  });
});
