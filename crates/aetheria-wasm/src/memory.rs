//! Linear-memory allocation, scratch buffer management, and global runtime state.

use std::alloc::{Layout, alloc, dealloc};
use std::cell::RefCell;
use std::collections::BTreeMap;
use std::ptr;
use std::slice;

use aetheria_sim::SimWorld;
use serde_json::{Value, json};

use crate::rollback::WasmNetSession;
use crate::state::WasmWorld;

#[derive(Default)]
pub(crate) struct RuntimeState {
    next_handle: u32,
    pub(crate) worlds: BTreeMap<u32, WasmWorld>,
    pub(crate) net_sessions: BTreeMap<u32, WasmNetSession>,
    pub(crate) loaded_apkg: Option<aetheria_spec::AssetPack>,
    pub(crate) result_buf: Vec<u8>,
    pub(crate) rgba_buf: Vec<u8>,
}

impl RuntimeState {
    pub(crate) fn alloc_handle(&mut self) -> u32 {
        if self.next_handle == 0 {
            self.next_handle = 1;
        }
        let h = self.next_handle;
        self.next_handle = self.next_handle.wrapping_add(1).max(1);
        h
    }

    pub(crate) fn set_result_bytes(&mut self, bytes: Vec<u8>) -> usize {
        let len = bytes.len();
        self.result_buf = bytes;
        len
    }

    pub(crate) fn set_result_json(&mut self, value: &Value) -> usize {
        let bytes = serde_json::to_vec(value)
            .unwrap_or_else(|e| format!(r#"{{"error":"json encode failed: {e}"}}"#).into_bytes());
        self.set_result_bytes(bytes)
    }

    pub(crate) fn set_error(&mut self, message: &str) -> usize {
        let val = json!({ "error": message });
        self.set_result_json(&val)
    }

    pub(crate) fn sim_mut_for_handle(&mut self, handle: u32) -> Option<&mut SimWorld> {
        if let Some(ww) = self.worlds.get_mut(&handle) {
            return Some(&mut ww.sim);
        }
        self.net_sessions
            .get_mut(&handle)
            .map(|ns| ns.session.sim_mut())
    }

    pub(crate) fn sim_for_handle(&self, handle: u32) -> Option<&SimWorld> {
        if let Some(ww) = self.worlds.get(&handle) {
            return Some(&ww.sim);
        }
        self.net_sessions.get(&handle).map(|ns| ns.session.sim())
    }
}

thread_local! {
    static STATE: RefCell<RuntimeState> = RefCell::new(RuntimeState::default());
}

pub(crate) fn with_state<R>(f: impl FnOnce(&mut RuntimeState) -> R) -> R {
    STATE.with(|cell| {
        let mut guard = cell.borrow_mut();
        f(&mut guard)
    })
}

pub(crate) fn read_bytes_slice(ptr: *const u8, len: usize) -> Result<Vec<u8>, &'static str> {
    if len == 0 {
        return Ok(Vec::new());
    }
    if ptr.is_null() {
        return Err("null input pointer");
    }
    // SAFETY: Caller supplies a valid guest/host linear-memory range of length `len`.
    let bytes = unsafe { slice::from_raw_parts(ptr, len) };
    Ok(bytes.to_vec())
}

pub(crate) fn read_utf8_slice(ptr: *const u8, len: usize) -> Result<String, &'static str> {
    let bytes = read_bytes_slice(ptr, len)?;
    String::from_utf8(bytes).map_err(|_| "invalid UTF-8 input")
}

/// Allocates `len` bytes in guest linear memory for passing string/JSON inputs.
#[unsafe(no_mangle)]
pub extern "C" fn aetheria_alloc(len: usize) -> *mut u8 {
    let size = len.max(1);
    let Ok(layout) = Layout::from_size_align(size, 1) else {
        return ptr::null_mut();
    };
    // SAFETY: `layout` has non-zero size and alignment 1.
    unsafe { alloc(layout) }
}

/// Frees a buffer previously allocated by [`aetheria_alloc`].
///
/// # Safety
///
/// `ptr` must be null or a pointer previously returned by [`aetheria_alloc`] with the same `len`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn aetheria_dealloc(ptr: *mut u8, len: usize) {
    if ptr.is_null() {
        return;
    }
    let size = len.max(1);
    if let Ok(layout) = Layout::from_size_align(size, 1) {
        // SAFETY: Matches the layout allocated by `aetheria_alloc`.
        unsafe { dealloc(ptr, layout) };
    }
}

/// Returns a pointer to the most recent UTF-8 JSON result buffer.
#[unsafe(no_mangle)]
pub extern "C" fn aetheria_result_ptr() -> *const u8 {
    with_state(|s| s.result_buf.as_ptr())
}

/// Returns a pointer to the most recent RGBA8 render output buffer.
#[unsafe(no_mangle)]
pub extern "C" fn aetheria_rgba_ptr() -> *const u8 {
    with_state(|s| s.rgba_buf.as_ptr())
}
