import { textEncoder } from './canonical';
import { ScriptHostSession } from './session';
import {
  HOST_MODULE_NAME,
  ScriptHostError,
  type RunScriptModuleOptions,
  type ScriptTickOutput,
} from './types';

/**
 * Instantiates a fresh `WebAssembly.Instance` wired to `aetheria_host`, enforces
 * memory/fuel/capability/float/payload guardrails, runs optional `on_load` and
 * `on_tick`, and returns the atomic canonical [`ScriptTickOutput`].
 */
export function runScriptModuleWithHost(options: RunScriptModuleOptions): ScriptTickOutput {
  const { meta, world, tick, dtTicks = 1, levelId, limits, importOverrides } = options;
  const session = new ScriptHostSession(meta, world, tick, limits);

  let activeMemory: WebAssembly.Memory | null = null;
  const hostImports = session.buildImports(() => activeMemory);
  const imports: WebAssembly.Imports = {
    ...importOverrides,
    [HOST_MODULE_NAME]: {
      ...(importOverrides?.[HOST_MODULE_NAME] ?? {}),
      ...hostImports,
    },
  };

  try {
    const compiled =
      options.module instanceof WebAssembly.Module
        ? options.module
        : new WebAssembly.Module(options.module);
    const instance = new WebAssembly.Instance(compiled, imports);

    const exportedMem = instance.exports.memory;
    if (exportedMem instanceof WebAssembly.Memory) {
      if (exportedMem.buffer.byteLength > session.limits.max_linear_memory_bytes) {
        return session.finish(
          new ScriptHostError(
            'script_trapped',
            `linear memory ${exportedMem.buffer.byteLength} exceeds cap ${session.limits.max_linear_memory_bytes}`,
          ),
        );
      }
      activeMemory = exportedMem;
    }

    if (levelId !== undefined && typeof instance.exports.on_load === 'function') {
      const onLoad = instance.exports.on_load as (...args: number[]) => number;
      let status: number;
      if (onLoad.length >= 2) {
        const bytes = textEncoder.encode(levelId);
        let ptr = 0;
        if (bytes.byteLength > 0) {
          if (typeof instance.exports.alloc !== 'function' || !activeMemory) {
            return session.finish(
              new ScriptHostError(
                'script_trapped',
                'guest `on_load(i32, i32) -> i32` requires exported `alloc(i32) -> i32` and `memory`',
              ),
            );
          }
          const allocFn = instance.exports.alloc as (len: number) => number;
          ptr = allocFn(bytes.byteLength) >>> 0;
          if (ptr + bytes.byteLength > activeMemory.buffer.byteLength) {
            return session.finish(
              new ScriptHostError('script_trapped', 'guest `alloc` returned out-of-bounds buffer'),
            );
          }
          new Uint8Array(activeMemory.buffer, ptr, bytes.byteLength).set(bytes);
        }
        status = onLoad(ptr, bytes.byteLength) | 0;
      } else {
        status = onLoad() | 0;
      }
      if (status !== 0) {
        return session.finish(
          new ScriptHostError('script_trapped', `guest \`on_load\` returned non-zero status ${status}`),
        );
      }
    }

    const onTickExport = instance.exports.on_tick;
    if (typeof onTickExport !== 'function') {
      return session.finish(
        new ScriptHostError('script_trapped', 'missing export `on_tick`'),
      );
    }

    let status: number;
    try {
      // Match `aetheria:sim@0.2.0` (`on_tick(u64, u32) -> i32`) first.
      status = (onTickExport as (t: bigint, dt: number) => number)(BigInt(tick), dtTicks >>> 0) | 0;
    } catch (callErr) {
      if (callErr instanceof TypeError) {
        // Allow minimal `(i32, i32) -> i32` or `() -> i32` guest modules.
        const fn = onTickExport as (...args: number[]) => number;
        status = (fn.length === 0 ? fn() : fn(tick | 0, dtTicks >>> 0)) | 0;
      } else {
        throw callErr;
      }
    }

    if (status !== 0) {
      return session.finish(
        new ScriptHostError('script_trapped', `guest \`on_tick\` returned non-zero status ${status}`),
      );
    }

    return session.finish(null);
  } catch (err) {
    return session.finish(err);
  }
}
