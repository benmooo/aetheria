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

wasm-budget:
    cargo build --offline --target wasm32-unknown-unknown --release -p aetheria-wasm && node scripts/verify_wasm_determinism.mjs

web-boot-smoke:
    cargo build --offline --target wasm32-unknown-unknown --release -p aetheria-wasm && node scripts/verify_web_bundle_boot.mjs

desktop-bundle-smoke:
    cargo build --offline --bin aetheria && node scripts/verify_desktop_bundle.mjs

perf-budget:
    cargo test --offline -p aetheria-blueprint --test perf_budget

bench-cpu:
    cargo test --offline --release -p aetheria-blueprint --test perf_budget -- --nocapture

gpu-bench:
    cargo test --offline -p aetheria-render --features wgpu-backend --test gpu_bench -- --nocapture

determinism-check:
    cargo run --release --bin aetheria-determinism-check -- --verify scripts/canonical_determinism_hashes.json

wasmtime-test:
    cargo test -p aetheria-script --features wasmtime-host

wgpu-test:
    cargo test -p aetheria-render --features wgpu-backend

audio-codecs-test:
    cargo test --offline -p aetheria-audio --features audio-codecs

native-desktop-check:
    cargo check --offline -p aetheria-player --features native-desktop

qa:
    node scripts/hill_climb_audit.mjs --strict-boundaries

hill-climb:
    node scripts/hill_climb_audit.mjs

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

ci: fmt lint feature-guard qa wasm-check test
