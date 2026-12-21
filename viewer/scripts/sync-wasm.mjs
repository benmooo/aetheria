import { copyFileSync, existsSync, mkdirSync, statSync } from 'node:fs';
import { dirname, resolve } from 'node:path';
import { fileURLToPath } from 'node:url';

const here = dirname(fileURLToPath(import.meta.url));
const src = resolve(here, '../../target/wasm32-unknown-unknown/release/aetheria_wasm.wasm');
const destDir = resolve(here, '../public');
const dest = resolve(destDir, 'aetheria_wasm.wasm');

if (!existsSync(src)) {
  console.error(`[sync-wasm] missing WASM artifact: ${src}`);
  console.error('Run: cargo build --target wasm32-unknown-unknown --release -p aetheria-wasm');
  process.exit(1);
}

mkdirSync(destDir, { recursive: true });
copyFileSync(src, dest);
const size = statSync(dest).size;
console.log(`[sync-wasm] copied ${src} -> ${dest} (${(size / 1024).toFixed(1)} KiB)`);
