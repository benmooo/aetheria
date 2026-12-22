set shell := ["zsh", "-cu"]

default: ci

fmt:
    cargo fmt --all -- --check

lint:
    cargo clippy --workspace --all-targets -- -D warnings

wasm-check:
    cargo wasm-check

wasm-slice:
    cargo build --target wasm32-unknown-unknown --release -p aetheria-wasm

wasm-determinism:
    node scripts/verify_wasm_determinism.mjs

determinism-check:
    cargo run --release --bin aetheria-determinism-check -- --verify scripts/canonical_determinism_hashes.json

wasmtime-test:
    cargo test -p aetheria-script --features wasmtime-host

wgpu-test:
    cargo test -p aetheria-render --features wgpu-backend

viewer-build:
    cd viewer && bun run typecheck && bun run build

test:
    cargo test --workspace

feature-guard:
    @set -e; \
    tree=$(cargo tree -e features -p aetheria-physics); \
    if printf '%s\n' "$tree" | grep -E 'rapier2d feature "(simd-stable|simd-nightly|simd8)"' >/dev/null; then \
        echo "ERROR: Forbidden rapier2d SIMD feature detected!" >&2; \
        exit 1; \
    fi; \
    echo "feature-guard: OK (no forbidden rapier2d SIMD features)"

ci: fmt lint feature-guard wasm-check test
