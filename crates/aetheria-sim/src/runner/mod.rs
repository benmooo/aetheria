//! Fixed-timestep `SimWorld`, `SimHooks` seam, `SimRunner` trait, rewind, diff, and replay verify.

mod exec;
mod sim_world;
#[cfg(test)]
mod tests;
mod traits;

pub use sim_world::{SimWorld, SimWorldBackup};
pub use traits::{
    NoopHooks, PhaseContext, ReplayVerifyReport, RewindReport, RunReport, RunRequest, SimHooks,
    SimRunner, StepReport,
};
