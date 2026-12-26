//! Multi-peer deterministic rollback network fuzzing and `ddmin` minimization
//! emitting replayable `*.netrepro.json` bundles (ADR-0012 §3).

mod fuzz_sim;
mod minimizer;
mod runner;
mod types;

pub use fuzz_sim::{FuzzSim, generate_input_schedule, seeded_input_frame};
pub use minimizer::minimize_net_repro_bundle;
pub use runner::{
    run_net_fuzz, run_net_fuzz_with, run_net_fuzz_with_injection, write_repro_bundles,
};
pub use types::{
    DEFAULT_FUZZ_SPEC_HASH, DEFAULT_NET_FUZZ_MINIMIZE_ATTEMPTS, DEFAULT_NET_FUZZ_PEER_TICKS,
    DesyncInjection, NET_FUZZ_INPUT_DOMAIN, NetFuzzConfig, NetFuzzDesync, NetFuzzFailureKind,
    NetFuzzPreset, NetFuzzReport, NetReproMinimization,
};
