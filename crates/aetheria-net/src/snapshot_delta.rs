//! Lossless, integrity-checked binary deltas between two snapshot byte buffers.
//!
//! The wire format is a fixed little-endian header followed by a deterministic
//! copy/insert op stream and a trailing `BLAKE3` footer covering the whole body:
//!
//! ```text
//! magic[4]="NASD" | version:u16 | flags:u16 | base_len:u32 | target_len:u32
//! base_hash[32] | target_hash[32] | ops_len:u32 | ops[ops_len] | blake3[32]
//! ```
//!
//! Decoding verifies magic, version, flags, declared sizes, footer checksum,
//! base length/hash, every op bound, reconstructed target length, and target hash.

use crate::error::NetError;

/// Magic prefix identifying encoded [`NetSnapshotDelta`] payloads.
pub const SNAPSHOT_DELTA_MAGIC: [u8; 4] = *b"NASD";

/// Current binary format version for [`NetSnapshotDelta`].
pub const SNAPSHOT_DELTA_VERSION: u16 = 1;

/// Upper bound on base, target, and encoded delta sizes (8 MiB).
pub const MAX_SNAPSHOT_DELTA_BYTES: usize = 8 * 1024 * 1024;

/// Upper bound on the number of ops accepted in a single delta stream.
pub const MAX_SNAPSHOT_DELTA_OPS: usize = 1 << 20;

const FLAGS_RESERVED: u16 = 0;
const HEADER_LEN: usize = 4 + 2 + 2 + 4 + 4 + 32 + 32 + 4;
const FOOTER_LEN: usize = 32;
const MIN_DELTA_LEN: usize = HEADER_LEN + FOOTER_LEN;

const OP_COPY: u8 = 0;
const OP_INSERT: u8 = 1;

fn codec_err(message: impl Into<String>) -> NetError {
    NetError::Codec(message.into())
}

/// Parsed snapshot delta carrying the metadata and op stream needed to rebuild a target.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct NetSnapshotDelta {
    base_len: u32,
    target_len: u32,
    base_hash: [u8; 32],
    target_hash: [u8; 32],
    ops: Vec<u8>,
}

impl NetSnapshotDelta {
    /// Encodes the lossless delta from `base` to `target` into [`SNAPSHOT_DELTA_MAGIC`] bytes.
    pub fn encode(base: &[u8], target: &[u8]) -> Result<Vec<u8>, NetError> {
        Self::build(base, target)?.to_bytes()
    }

    /// Decodes `bytes` against `base`, returning the verified reconstructed target.
    pub fn decode(base: &[u8], bytes: &[u8]) -> Result<Vec<u8>, NetError> {
        Self::from_bytes(bytes)?.apply(base)
    }

    /// Applies this delta to `base`, verifying base identity and the reconstructed target hash.
    pub fn apply(&self, base: &[u8]) -> Result<Vec<u8>, NetError> {
        let base_len = self.base_len as usize;
        let target_len = self.target_len as usize;
        if base.len() != base_len {
            return Err(codec_err(format!(
                "snapshot delta base length mismatch: expected {base_len}, got {}",
                base.len()
            )));
        }
        if base_len > MAX_SNAPSHOT_DELTA_BYTES || target_len > MAX_SNAPSHOT_DELTA_BYTES {
            return Err(codec_err("snapshot delta declared length exceeds limit"));
        }
        if *blake3::hash(base).as_bytes() != self.base_hash {
            return Err(codec_err("snapshot delta base hash mismatch"));
        }

        let mut out = Vec::with_capacity(target_len);
        let mut cursor = 0usize;
        let mut op_count = 0usize;
        while cursor < self.ops.len() {
            op_count = op_count.saturating_add(1);
            if op_count > MAX_SNAPSHOT_DELTA_OPS {
                return Err(codec_err(format!(
                    "snapshot delta op count exceeds {MAX_SNAPSHOT_DELTA_OPS}"
                )));
            }
            let opcode = self.ops[cursor];
            cursor += 1;
            match opcode {
                OP_COPY => {
                    let header = self
                        .ops
                        .get(cursor..cursor.saturating_add(8))
                        .ok_or_else(|| codec_err("snapshot delta truncated copy op"))?;
                    let header: [u8; 8] = header
                        .try_into()
                        .map_err(|_| codec_err("snapshot delta truncated copy op"))?;
                    cursor += 8;
                    let offset =
                        u32::from_le_bytes([header[0], header[1], header[2], header[3]]) as usize;
                    let len =
                        u32::from_le_bytes([header[4], header[5], header[6], header[7]]) as usize;
                    let end = offset
                        .checked_add(len)
                        .ok_or_else(|| codec_err("snapshot delta copy range overflow"))?;
                    if end > base.len() {
                        return Err(codec_err(format!(
                            "snapshot delta copy range {offset}..{end} out of base bounds {}",
                            base.len()
                        )));
                    }
                    let new_len = out
                        .len()
                        .checked_add(len)
                        .ok_or_else(|| codec_err("snapshot delta output length overflow"))?;
                    if new_len > target_len {
                        return Err(codec_err(
                            "snapshot delta copy exceeds declared target length",
                        ));
                    }
                    out.extend_from_slice(&base[offset..end]);
                }
                OP_INSERT => {
                    let len_bytes = self
                        .ops
                        .get(cursor..cursor.saturating_add(4))
                        .ok_or_else(|| codec_err("snapshot delta truncated insert op"))?;
                    let len_bytes: [u8; 4] = len_bytes
                        .try_into()
                        .map_err(|_| codec_err("snapshot delta truncated insert op"))?;
                    cursor += 4;
                    let len = u32::from_le_bytes(len_bytes) as usize;
                    let payload = self
                        .ops
                        .get(cursor..cursor.saturating_add(len))
                        .ok_or_else(|| codec_err("snapshot delta insert overruns op stream"))?;
                    cursor += len;
                    let new_len = out
                        .len()
                        .checked_add(len)
                        .ok_or_else(|| codec_err("snapshot delta output length overflow"))?;
                    if new_len > target_len {
                        return Err(codec_err(
                            "snapshot delta insert exceeds declared target length",
                        ));
                    }
                    out.extend_from_slice(payload);
                }
                other => {
                    return Err(codec_err(format!("snapshot delta unknown opcode {other}")));
                }
            }
        }

        if out.len() != target_len {
            return Err(codec_err(format!(
                "snapshot delta target length mismatch: expected {target_len}, got {}",
                out.len()
            )));
        }
        if *blake3::hash(&out).as_bytes() != self.target_hash {
            return Err(codec_err("snapshot delta target hash mismatch"));
        }
        Ok(out)
    }

    /// Base buffer length declared by this delta.
    #[must_use]
    pub const fn base_len(&self) -> u32 {
        self.base_len
    }

    /// Target buffer length declared by this delta.
    #[must_use]
    pub const fn target_len(&self) -> u32 {
        self.target_len
    }

    /// `BLAKE3` digest of the base buffer declared by this delta.
    #[must_use]
    pub const fn base_hash(&self) -> [u8; 32] {
        self.base_hash
    }

    /// `BLAKE3` digest of the target buffer declared by this delta.
    #[must_use]
    pub const fn target_hash(&self) -> [u8; 32] {
        self.target_hash
    }

    /// Encoded length of the delta op stream.
    #[must_use]
    pub fn ops_len(&self) -> usize {
        self.ops.len()
    }

    fn build(base: &[u8], target: &[u8]) -> Result<Self, NetError> {
        if base.len() > MAX_SNAPSHOT_DELTA_BYTES {
            return Err(codec_err(format!(
                "snapshot base length {} exceeds max {MAX_SNAPSHOT_DELTA_BYTES}",
                base.len()
            )));
        }
        if target.len() > MAX_SNAPSHOT_DELTA_BYTES {
            return Err(codec_err(format!(
                "snapshot target length {} exceeds max {MAX_SNAPSHOT_DELTA_BYTES}",
                target.len()
            )));
        }
        let base_len = u32::try_from(base.len())
            .map_err(|_| codec_err("snapshot base length does not fit u32"))?;
        let target_len = u32::try_from(target.len())
            .map_err(|_| codec_err("snapshot target length does not fit u32"))?;

        let min_len = base.len().min(target.len());
        let prefix = base[..min_len]
            .iter()
            .zip(target[..min_len].iter())
            .take_while(|(a, b)| a == b)
            .count();
        let rem = min_len - prefix;
        let suffix = base[base.len() - rem..]
            .iter()
            .rev()
            .zip(target[target.len() - rem..].iter().rev())
            .take_while(|(a, b)| a == b)
            .count();

        let mut ops = Vec::with_capacity(HEADER_LEN + FOOTER_LEN);
        if prefix > 0 {
            push_copy_op(&mut ops, 0, prefix)?;
        }
        let middle = &target[prefix..target.len() - suffix];
        if !middle.is_empty() {
            let mid_len = u32::try_from(middle.len())
                .map_err(|_| codec_err("snapshot insert length does not fit u32"))?;
            ops.push(OP_INSERT);
            ops.extend_from_slice(&mid_len.to_le_bytes());
            ops.extend_from_slice(middle);
        }
        if suffix > 0 {
            push_copy_op(&mut ops, base.len() - suffix, suffix)?;
        }

        Ok(Self {
            base_len,
            target_len,
            base_hash: *blake3::hash(base).as_bytes(),
            target_hash: *blake3::hash(target).as_bytes(),
            ops,
        })
    }

    fn to_bytes(&self) -> Result<Vec<u8>, NetError> {
        if self.ops.len() > MAX_SNAPSHOT_DELTA_OPS {
            return Err(codec_err(format!(
                "snapshot delta op stream length {} exceeds max {MAX_SNAPSHOT_DELTA_OPS}",
                self.ops.len()
            )));
        }
        let total_len = HEADER_LEN
            .checked_add(self.ops.len())
            .and_then(|len| len.checked_add(FOOTER_LEN))
            .ok_or_else(|| codec_err("snapshot delta encoded length overflow"))?;
        if total_len > MAX_SNAPSHOT_DELTA_BYTES {
            return Err(codec_err(format!(
                "snapshot delta encoded length {total_len} exceeds max {MAX_SNAPSHOT_DELTA_BYTES}"
            )));
        }
        if self.base_len as usize > MAX_SNAPSHOT_DELTA_BYTES
            || self.target_len as usize > MAX_SNAPSHOT_DELTA_BYTES
        {
            return Err(codec_err("snapshot delta declared length exceeds limit"));
        }
        let ops_len = u32::try_from(self.ops.len())
            .map_err(|_| codec_err("snapshot delta ops length does not fit u32"))?;

        let mut out = Vec::with_capacity(total_len);
        out.extend_from_slice(&SNAPSHOT_DELTA_MAGIC);
        out.extend_from_slice(&SNAPSHOT_DELTA_VERSION.to_le_bytes());
        out.extend_from_slice(&FLAGS_RESERVED.to_le_bytes());
        out.extend_from_slice(&self.base_len.to_le_bytes());
        out.extend_from_slice(&self.target_len.to_le_bytes());
        out.extend_from_slice(&self.base_hash);
        out.extend_from_slice(&self.target_hash);
        out.extend_from_slice(&ops_len.to_le_bytes());
        out.extend_from_slice(&self.ops);
        let footer = blake3::hash(&out);
        out.extend_from_slice(footer.as_bytes());
        Ok(out)
    }

    fn from_bytes(bytes: &[u8]) -> Result<Self, NetError> {
        if bytes.len() > MAX_SNAPSHOT_DELTA_BYTES {
            return Err(codec_err(format!(
                "snapshot delta length {} exceeds max {MAX_SNAPSHOT_DELTA_BYTES}",
                bytes.len()
            )));
        }
        if bytes.len() < MIN_DELTA_LEN {
            return Err(codec_err("snapshot delta truncated header or footer"));
        }
        if bytes[..SNAPSHOT_DELTA_MAGIC.len()] != SNAPSHOT_DELTA_MAGIC {
            return Err(codec_err("missing or invalid NASD magic"));
        }
        let version = u16::from_le_bytes([bytes[4], bytes[5]]);
        if version != SNAPSHOT_DELTA_VERSION {
            return Err(NetError::UnsupportedVersion {
                actual: version,
                expected: SNAPSHOT_DELTA_VERSION,
            });
        }
        let flags = u16::from_le_bytes([bytes[6], bytes[7]]);
        if flags != FLAGS_RESERVED {
            return Err(codec_err(format!(
                "unsupported snapshot delta flags {flags:#06x}"
            )));
        }
        let base_len = u32::from_le_bytes([bytes[8], bytes[9], bytes[10], bytes[11]]);
        let target_len = u32::from_le_bytes([bytes[12], bytes[13], bytes[14], bytes[15]]);
        if base_len as usize > MAX_SNAPSHOT_DELTA_BYTES {
            return Err(codec_err(format!(
                "snapshot delta base_len {base_len} exceeds max {MAX_SNAPSHOT_DELTA_BYTES}"
            )));
        }
        if target_len as usize > MAX_SNAPSHOT_DELTA_BYTES {
            return Err(codec_err(format!(
                "snapshot delta target_len {target_len} exceeds max {MAX_SNAPSHOT_DELTA_BYTES}"
            )));
        }
        let base_hash: [u8; 32] = bytes[16..48]
            .try_into()
            .map_err(|_| codec_err("snapshot delta malformed base hash"))?;
        let target_hash: [u8; 32] = bytes[48..80]
            .try_into()
            .map_err(|_| codec_err("snapshot delta malformed target hash"))?;
        let ops_len_u32 = u32::from_le_bytes([bytes[80], bytes[81], bytes[82], bytes[83]]);
        let ops_len = ops_len_u32 as usize;
        if ops_len > MAX_SNAPSHOT_DELTA_BYTES {
            return Err(codec_err(format!(
                "snapshot delta ops_len {ops_len} exceeds max {MAX_SNAPSHOT_DELTA_BYTES}"
            )));
        }
        let expected_len = HEADER_LEN
            .checked_add(ops_len)
            .and_then(|len| len.checked_add(FOOTER_LEN))
            .ok_or_else(|| codec_err("snapshot delta declared length overflow"))?;
        if expected_len != bytes.len() {
            return Err(codec_err(format!(
                "snapshot delta length mismatch: declared {expected_len}, got {}",
                bytes.len()
            )));
        }

        let body_end = bytes.len() - FOOTER_LEN;
        let computed = blake3::hash(&bytes[..body_end]);
        if computed.as_bytes().as_slice() != &bytes[body_end..] {
            return Err(codec_err("snapshot delta footer checksum mismatch"));
        }

        let ops = bytes[HEADER_LEN..HEADER_LEN + ops_len].to_vec();
        Ok(Self {
            base_len,
            target_len,
            base_hash,
            target_hash,
            ops,
        })
    }
}

fn push_copy_op(ops: &mut Vec<u8>, offset: usize, len: usize) -> Result<(), NetError> {
    let offset = u32::try_from(offset).map_err(|_| codec_err("snapshot copy offset overflow"))?;
    let len = u32::try_from(len).map_err(|_| codec_err("snapshot copy length overflow"))?;
    ops.push(OP_COPY);
    ops.extend_from_slice(&offset.to_le_bytes());
    ops.extend_from_slice(&len.to_le_bytes());
    Ok(())
}

/// Encodes the lossless snapshot delta from `base` to `target`.
pub fn encode_snapshot_delta(base: &[u8], target: &[u8]) -> Result<Vec<u8>, NetError> {
    NetSnapshotDelta::encode(base, target)
}

/// Decodes `delta_bytes` against `base`, returning the verified reconstructed target.
pub fn decode_snapshot_delta(base: &[u8], delta_bytes: &[u8]) -> Result<Vec<u8>, NetError> {
    NetSnapshotDelta::decode(base, delta_bytes)
}
