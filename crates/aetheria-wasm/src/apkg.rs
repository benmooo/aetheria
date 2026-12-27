//! In-WASM canonical `.apkg` asset pack loading export.

use serde_json::json;

use crate::memory::{read_bytes_slice, with_state};

/// Decodes a canonical `.apkg` byte stream from guest linear memory.
///
/// On success the decoded [`aetheria_spec::AssetPack`] is retained in the WASM runtime
/// state and a compact metadata JSON document is written to the shared result buffer.
/// On failure a structured `{ "error": ... }` JSON document is returned.
#[unsafe(no_mangle)]
pub extern "C" fn aetheria_load_apkg(ptr: *const u8, len: usize) -> usize {
    let bytes = match read_bytes_slice(ptr, len) {
        Ok(bytes) => bytes,
        Err(msg) => return with_state(|s| s.set_error(msg)),
    };
    let pack = match aetheria_spec::AssetPack::decode(&bytes) {
        Ok(pack) => pack,
        Err(err) => {
            return with_state(|s| s.set_error(&format!("failed decoding .apkg: {err}")));
        }
    };
    let entries = pack.len();
    let blobs = pack.blob_count();
    let pack_hash = pack.pack_hash().to_hex();
    let byte_len = bytes.len();
    with_state(|state| {
        let reloaded = state.loaded_apkg.replace(pack).is_some();
        let result = json!({
            "ok": true,
            "entries": entries,
            "blobs": blobs,
            "pack_hash": pack_hash,
            "bytes": byte_len,
            "reloaded": reloaded,
        });
        state.set_result_json(&result)
    })
}
