//! Horizon 6 & Horizon 7 command implementations for `aetheria-protocol`:
//! - `asset.ingest` (`aetheria_spec::ingest`)
//! - `bench.agent` (`aetheria_verify::agent_bench`)
//! - `verify.feel` (`aetheria_verify::feel`)
//! - `net.session` (`aetheria_net::{RollbackSession, SimFaultMesh}`)
//! - `verify.net_fuzz` (lightweight multi-peer `SimFaultMesh` fuzz runner + `.netrepro.json`)
//! - `build.package` (release bundle + `release_manifest.json` + gzipped WASM size budget gate)
//! - `profile.capture` (`aetheria_sim::Profiler` + `aetheria_render::RenderProfiler`)

mod asset_ingest;
mod bench_agent;
mod build_package;
mod desktop_launcher;
mod net_session;
mod profile_capture;
mod verify_feel;
mod verify_net_fuzz;
mod web_runtime_js;

use std::io::Read;
use std::path::{Path, PathBuf};

use aetheria_spec::ingest::write_file_atomic;

use crate::error::{ErrorCode, ProtocolError};
use crate::session::EMBEDDED_BLUEPRINT_URI;

use self::asset_ingest::map_ingest_err;

pub use self::asset_ingest::{
    AssetIngestInlineFile, AssetIngestParams, AssetIngestResult, handle_asset_ingest,
};
pub use self::bench_agent::{BenchAgentParams, BenchAgentResult, handle_bench_agent};
pub use self::build_package::{
    BuildPackageParams, BuildPackageResult, ReleaseManifest, handle_build_package,
};
pub use self::net_session::{
    LocalNetSession, NetSessionAction, NetSessionEventView, NetSessionParams, NetSessionResult,
    RollbackStatsView, SimFaultStatsView, handle_net_session,
};
pub use self::profile_capture::{
    ProfileCaptureParams, ProfileCaptureResult, handle_profile_capture,
};
pub use self::verify_feel::{VerifyFeelParams, handle_verify_feel};
pub use self::verify_net_fuzz::{
    NetFuzzDesync, VerifyNetFuzzParams, VerifyNetFuzzResult, handle_verify_net_fuzz,
};

/// Default runtime WASM gzipped release budget (`2.5 MiB`, ADR-0012 §4.1).
pub const DEFAULT_MAX_RUNTIME_GZIP_BYTES: u64 = 2_621_440;
/// Default benchmark suite directory relative to workspace root.
pub const DEFAULT_BENCH_SUITE_DIR: &str = "benchmarks/agent_tasks";
/// Default MIT license notice written into packaged release bundles.
pub const DEFAULT_LICENSE_NOTICE: &str = "Aetheria Engine — Licensed under the MIT License.\nGame project assets and scripts retain their respective project licenses.\n";

// ---------------------------------------------------------------------------
// Shared helpers
// ---------------------------------------------------------------------------

pub(super) const fn default_true() -> bool {
    true
}

pub(super) fn resolve_optional_disk_root(
    project_path: Option<&str>,
) -> Result<Option<PathBuf>, ProtocolError> {
    match project_path {
        None | Some(EMBEDDED_BLUEPRINT_URI) | Some("") => Ok(None),
        Some(raw) => {
            let canon = std::fs::canonicalize(raw).map_err(|err| {
                ProtocolError::path_escape(format!("Invalid project_path `{raw}`: {err}"))
            })?;
            Ok(Some(canon))
        }
    }
}

pub(super) fn read_file_bytes(path: &Path) -> Result<Vec<u8>, ProtocolError> {
    let mut file = std::fs::File::open(path).map_err(|e| {
        ProtocolError::new(
            ErrorCode::ErrInternal,
            format!("failed opening `{}`: {e}", path.display()),
        )
    })?;
    let mut buf = Vec::new();
    file.read_to_end(&mut buf).map_err(|e| {
        ProtocolError::new(
            ErrorCode::ErrInternal,
            format!("failed reading `{}`: {e}", path.display()),
        )
    })?;
    Ok(buf)
}

pub(super) fn write_output_path(raw_path: &str, bytes: &[u8]) -> Result<String, ProtocolError> {
    let target = PathBuf::from(raw_path);
    let parent = target.parent().unwrap_or_else(|| Path::new("."));
    let parent = if parent.as_os_str().is_empty() {
        Path::new(".")
    } else {
        parent
    };
    std::fs::create_dir_all(parent).map_err(|e| {
        ProtocolError::new(
            ErrorCode::ErrInternal,
            format!("failed creating parent dir `{}`: {e}", parent.display()),
        )
    })?;
    let canon_parent = std::fs::canonicalize(parent).map_err(|e| {
        ProtocolError::new(
            ErrorCode::ErrInternal,
            format!("failed canonicalizing `{}`: {e}", parent.display()),
        )
    })?;
    let file_name = target.file_name().and_then(|s| s.to_str()).ok_or_else(|| {
        ProtocolError::invalid_params(format!("invalid output path `{raw_path}`"))
    })?;
    let full = write_file_atomic(&canon_parent, file_name, bytes).map_err(map_ingest_err)?;
    Ok(full.display().to_string())
}
