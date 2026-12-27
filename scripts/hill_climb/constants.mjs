import path from "node:path";
import { fileURLToPath } from "node:url";

const __filename = fileURLToPath(import.meta.url);
const __dirname = path.dirname(__filename);

export const ROOT = path.resolve(__dirname, "..", "..");

export const TARGET_LOC = 600;
export const WARN_LOC = 800;
export const SEVERE_LOC = 1000;
export const EXCESS_CEILING = 15000;

export const SIM_CRATES = [
  "aetheria-math",
  "aetheria-ecs",
  "aetheria-physics",
  "aetheria-spec",
  "aetheria-script",
  "aetheria-sim",
  "aetheria-gameplay",
  "aetheria-guest-sdk",
];

export const FORBIDDEN_SIM_DEPS = [
  "wgpu",
  "winit",
  "cpal",
  "gilrs",
  "tiny-skia",
  "tokio",
  "aetheria-ui",
  "aetheria-audio",
  "aetheria-render",
  "aetheria-net",
];

export const EXPECTED_WASM_CHECK_CRATES = [
  "aetheria-math",
  "aetheria-ecs",
  "aetheria-physics",
  "aetheria-spec",
  "aetheria-script",
  "aetheria-sim",
  "aetheria-blueprint",
  "aetheria-perception",
  "aetheria-render",
  "aetheria-audio",
  "aetheria-ui",
  "aetheria-gameplay",
  "aetheria-net",
  "aetheria-guest-sdk",
  "aetheria-wasm",
];
