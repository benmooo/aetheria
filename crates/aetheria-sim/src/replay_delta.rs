//! Compact, lossless binary codec for [`ReplayLogV2`].
//!
//! The `AERD` wire format combines delta coding with run-length encoding:
//!
//! * magic bytes `AERD` followed by a little-endian `u16` codec version and a
//!   flags byte (bit 0 selects [`HoldMode::Neutral`]);
//! * LEB128 varints for unsigned values and zigzag LEB128 varints for signed
//!   deltas (tick deltas use wrapping `u64` difference so any tick ordering
//!   round-trips exactly);
//! * input rows are emitted sequentially so arbitrary row order is preserved;
//!   consecutive rows with identical payload fields and a constant tick stride
//!   collapse into a single run token covering two or more rows, and a row whose
//!   payload matches the last payload for that player uses a reference token;
//! * all metadata strings, script hashes, checkpoints, and expected violations
//!   are encoded losslessly with explicit bounds checks.
//!
//! Decoding rejects bad magic/version, unknown flags, non-canonical or overlong
//! varints, out-of-range field values, oversized counts/strings, truncated
//! input, and trailing bytes with [`SimError::InvalidReplay`].

use std::collections::BTreeMap;

use crate::error::SimError;
use crate::input::{HoldMode, ReplayCheckpoint, ReplayInputEntryV2, ReplayLogV2};

const MAGIC: [u8; 4] = *b"AERD";
const CODEC_VERSION: u16 = 1;
const FLAG_HOLD_NEUTRAL: u8 = 0x01;
const TOKEN_SINGLE: u8 = 0x00;
const TOKEN_RUN: u8 = 0x01;
const TOKEN_LAST_PAYLOAD: u8 = 0x02;
const MAX_ENCODED_BYTES: usize = 64 * 1024 * 1024;
const MAX_STRING_BYTES: usize = 16 * 1024 * 1024;
const MAX_INPUT_ENTRIES: usize = 1_048_576;
const MAX_CHECKPOINTS: usize = 1_048_576;
const MAX_SCRIPT_HASHES: usize = 65_536;
const MAX_VIOLATIONS: usize = 1_048_576;
const MAX_PREALLOC: usize = 4096;

/// Lossless delta + RLE codec for [`ReplayLogV2`].
///
/// Use [`ReplayDeltaCodec::encode`] and [`ReplayDeltaCodec::decode`] for the
/// compact binary representation, or the free functions
/// [`encode_replay_delta`] and [`decode_replay_delta`].
#[derive(Copy, Clone, Debug, Default, Eq, PartialEq)]
pub struct ReplayDeltaCodec;

/// Summary statistics for an encoded replay delta stream.
#[derive(Copy, Clone, Debug, Default, Eq, PartialEq)]
pub struct ReplayDeltaStats {
    /// Total encoded byte length.
    pub encoded_bytes: usize,
    /// Number of input rows reconstructed from the stream.
    pub input_count: usize,
    /// Number of run-length tokens (each covering two or more input rows).
    pub run_count: usize,
    /// Number of single-entry tokens.
    pub single_count: usize,
}
impl ReplayDeltaCodec {
    /// Returns the four-byte `AERD` magic prefix.
    #[must_use]
    pub const fn magic() -> [u8; 4] {
        MAGIC
    }
    /// Returns the container format version written by this codec.
    #[must_use]
    pub const fn format_version() -> u16 {
        CODEC_VERSION
    }

    /// Encodes `log` into the compact `AERD` binary format.
    pub fn encode(log: &ReplayLogV2) -> Result<Vec<u8>, SimError> {
        encode_replay_delta(log)
    }

    /// Decodes an `AERD` binary payload back into a [`ReplayLogV2`].
    pub fn decode(bytes: &[u8]) -> Result<ReplayLogV2, SimError> {
        decode_replay_delta(bytes)
    }

    /// Decodes a payload and reports its compression statistics.
    pub fn encoded_stats(bytes: &[u8]) -> Result<ReplayDeltaStats, SimError> {
        let decoded = decode_impl(bytes)?;
        Ok(ReplayDeltaStats {
            encoded_bytes: bytes.len(),
            input_count: decoded.log.inputs.len(),
            run_count: decoded.runs,
            single_count: decoded.singles,
        })
    }
}

/// Encodes a [`ReplayLogV2`] losslessly into the compact `AERD` binary format.
pub fn encode_replay_delta(log: &ReplayLogV2) -> Result<Vec<u8>, SimError> {
    validate_log(log)?;
    let mut out = Vec::new();
    out.extend_from_slice(&MAGIC);
    out.extend_from_slice(&CODEC_VERSION.to_le_bytes());
    out.push(match log.hold_mode {
        HoldMode::HoldLast => 0,
        HoldMode::Neutral => FLAG_HOLD_NEUTRAL,
    });
    put_uvarint(&mut out, u64::from(log.format_version));
    put_string(&mut out, &log.engine_version);
    put_string(&mut out, &log.blueprint);
    put_string(&mut out, &log.spec_hash);
    put_uvarint(&mut out, log.script_hashes.len() as u64);
    for (key, value) in &log.script_hashes {
        put_string(&mut out, key);
        put_string(&mut out, value);
    }
    put_string(&mut out, &log.level_id);
    put_uvarint(&mut out, log.seed);
    put_uvarint(&mut out, u64::from(log.tick_hz));
    put_uvarint(&mut out, log.total_ticks);

    encode_inputs(&mut out, &log.inputs);

    put_uvarint(&mut out, log.expected_checkpoints.len() as u64);
    let mut prev_tick = 0_u64;
    for checkpoint in &log.expected_checkpoints {
        let delta = checkpoint.tick.wrapping_sub(prev_tick) as i64;
        put_ivarint(&mut out, delta);
        put_string(&mut out, &checkpoint.hash);
        prev_tick = checkpoint.tick;
    }
    put_uvarint(&mut out, log.expected_violations.len() as u64);
    for violation in &log.expected_violations {
        put_string(&mut out, violation);
    }
    if out.len() > MAX_ENCODED_BYTES {
        return Err(corrupt("encoded replay delta exceeds size limit"));
    }
    Ok(out)
}

/// Decodes an `AERD` binary payload into a [`ReplayLogV2`].
pub fn decode_replay_delta(bytes: &[u8]) -> Result<ReplayLogV2, SimError> {
    decode_impl(bytes).map(|decoded| decoded.log)
}

/// Encodes the input row list, applying run-length and payload-reference coding.
fn encode_inputs(out: &mut Vec<u8>, inputs: &[ReplayInputEntryV2]) {
    put_uvarint(out, inputs.len() as u64);
    let mut prev_tick = 0_u64;
    let mut prev_player = 0_u8;
    let mut last_payload = [None; 256];
    let mut index = 0_usize;
    while index < inputs.len() {
        let first = inputs[index];
        let payload = Payload::from_entry(&first);
        let mut run_len = 0_usize;
        let mut stride = 0_i64;
        if let Some(second) = inputs.get(index + 1)
            && second.player_id == first.player_id
            && Payload::from_entry(second) == payload
        {
            stride = second.tick.wrapping_sub(first.tick) as i64;
            run_len = 2;
            let mut last_tick = second.tick;
            while let Some(next) = inputs.get(index + run_len) {
                let next_stride = next.tick.wrapping_sub(last_tick) as i64;
                if next.player_id != first.player_id
                    || next_stride != stride
                    || Payload::from_entry(next) != payload
                {
                    break;
                }
                last_tick = next.tick;
                run_len += 1;
            }
        }
        let tick_delta = first.tick.wrapping_sub(prev_tick) as i64;
        let player_delta = i64::from(first.player_id) - i64::from(prev_player);
        if run_len >= 2 {
            out.push(TOKEN_RUN);
            put_ivarint(out, tick_delta);
            put_ivarint(out, player_delta);
            put_payload(out, payload);
            put_uvarint(out, run_len as u64);
            put_ivarint(out, stride);
            let last_step = (run_len - 1) as u64;
            prev_tick = first
                .tick
                .wrapping_add((stride as u64).wrapping_mul(last_step));
            index += run_len;
        } else if last_payload[usize::from(first.player_id)] == Some(payload) {
            out.push(TOKEN_LAST_PAYLOAD);
            put_ivarint(out, tick_delta);
            put_ivarint(out, player_delta);
            prev_tick = first.tick;
            index += 1;
        } else {
            out.push(TOKEN_SINGLE);
            put_ivarint(out, tick_delta);
            put_ivarint(out, player_delta);
            put_payload(out, payload);
            prev_tick = first.tick;
            index += 1;
        }
        last_payload[usize::from(first.player_id)] = Some(payload);
        prev_player = first.player_id;
    }
}

/// Non-tick payload fields of a single input row.
#[derive(Copy, Clone, Debug, Eq, PartialEq)]
struct Payload {
    move_x: i8,
    move_y: i8,
    aim_x: i16,
    aim_y: i16,
    action_bits: u32,
}

impl Payload {
    /// Extracts the payload fields from a replay input row.
    fn from_entry(entry: &ReplayInputEntryV2) -> Self {
        Self {
            move_x: entry.move_x,
            move_y: entry.move_y,
            aim_x: entry.aim_x,
            aim_y: entry.aim_y,
            action_bits: entry.action_bits,
        }
    }
}

/// Writes the non-tick payload fields of an input entry.
fn put_payload(out: &mut Vec<u8>, payload: Payload) {
    put_ivarint(out, i64::from(payload.move_x));
    put_ivarint(out, i64::from(payload.move_y));
    put_ivarint(out, i64::from(payload.aim_x));
    put_ivarint(out, i64::from(payload.aim_y));
    put_uvarint(out, u64::from(payload.action_bits));
}

/// Reads the non-tick payload fields of an input entry.
fn read_payload(reader: &mut Reader<'_>) -> Result<Payload, SimError> {
    Ok(Payload {
        move_x: reader.read_i8()?,
        move_y: reader.read_i8()?,
        aim_x: reader.read_i16()?,
        aim_y: reader.read_i16()?,
        action_bits: u32::try_from(reader.read_uvarint()?)
            .map_err(|_| corrupt("decoded action_bits out of u32 range"))?,
    })
}

/// Fully decoded payload plus token counters collected during decoding.
struct DecodedDelta {
    log: ReplayLogV2,
    runs: usize,
    singles: usize,
}

/// Rejects logs that cannot be represented within the codec's documented limits.
fn validate_log(log: &ReplayLogV2) -> Result<(), SimError> {
    validate_string(&log.engine_version, "engine_version")?;
    validate_string(&log.blueprint, "blueprint")?;
    validate_string(&log.spec_hash, "spec_hash")?;
    validate_string(&log.level_id, "level_id")?;
    validate_count(log.script_hashes.len(), MAX_SCRIPT_HASHES, "script_hashes")?;
    for (key, value) in &log.script_hashes {
        validate_string(key, "script hash key")?;
        validate_string(value, "script hash value")?;
    }
    validate_count(log.inputs.len(), MAX_INPUT_ENTRIES, "inputs")?;
    validate_count(
        log.expected_checkpoints.len(),
        MAX_CHECKPOINTS,
        "expected_checkpoints",
    )?;
    for checkpoint in &log.expected_checkpoints {
        validate_string(&checkpoint.hash, "checkpoint hash")?;
    }
    validate_count(
        log.expected_violations.len(),
        MAX_VIOLATIONS,
        "expected_violations",
    )?;
    for violation in &log.expected_violations {
        validate_string(violation, "expected_violation")?;
    }
    Ok(())
}

/// Rejects a single string exceeding the codec string length limit.
fn validate_string(value: &str, field: &str) -> Result<(), SimError> {
    if value.len() > MAX_STRING_BYTES {
        return Err(corrupt(&format!("{field} exceeds string length limit")));
    }
    Ok(())
}

/// Rejects a collection whose element count exceeds the codec limit.
fn validate_count(count: usize, max: usize, field: &str) -> Result<(), SimError> {
    if count > max {
        return Err(corrupt(&format!("{field} exceeds entry limit {max}")));
    }
    Ok(())
}

/// Decodes the full payload and collects token statistics.
fn decode_impl(bytes: &[u8]) -> Result<DecodedDelta, SimError> {
    if bytes.len() > MAX_ENCODED_BYTES {
        return Err(corrupt("encoded replay delta exceeds size limit"));
    }
    let mut reader = Reader::new(bytes);
    let magic = reader.read_exact(4)?;
    if magic != MAGIC {
        return Err(corrupt("bad magic bytes (expected AERD)"));
    }
    let version = u16::from_le_bytes([reader.read_u8()?, reader.read_u8()?]);
    if version != CODEC_VERSION {
        return Err(corrupt(&format!(
            "unsupported replay delta version {version} (expected {CODEC_VERSION})"
        )));
    }
    let flags = reader.read_u8()?;
    if flags & !FLAG_HOLD_NEUTRAL != 0 {
        return Err(corrupt("unknown replay delta flags"));
    }
    let hold_mode = if flags & FLAG_HOLD_NEUTRAL != 0 {
        HoldMode::Neutral
    } else {
        HoldMode::HoldLast
    };

    let format_version = u16::try_from(reader.read_uvarint()?)
        .map_err(|_| corrupt("decoded format_version out of u16 range"))?;
    let engine_version = reader.read_string()?;
    let blueprint = reader.read_string()?;
    let spec_hash = reader.read_string()?;
    let script_count = reader.read_count(MAX_SCRIPT_HASHES, "script_hashes")?;
    let mut script_hashes = BTreeMap::new();
    for _ in 0..script_count {
        let key = reader.read_string()?;
        let value = reader.read_string()?;
        if script_hashes.insert(key, value).is_some() {
            return Err(corrupt("duplicate script hash key"));
        }
    }
    let level_id = reader.read_string()?;
    let seed = reader.read_uvarint()?;
    let tick_hz = u32::try_from(reader.read_uvarint()?)
        .map_err(|_| corrupt("decoded tick_hz out of u32 range"))?;
    let total_ticks = reader.read_uvarint()?;

    let input_count = reader.read_count(MAX_INPUT_ENTRIES, "inputs")?;
    let mut inputs = Vec::with_capacity(input_count.min(MAX_PREALLOC));
    let mut prev_tick = 0_u64;
    let mut prev_player = 0_u8;
    let mut last_payload = [None; 256];
    let mut runs = 0_usize;
    let mut singles = 0_usize;
    while inputs.len() < input_count {
        let token = reader.read_u8()?;
        let delta = reader.read_ivarint()?;
        let tick = prev_tick.wrapping_add(delta as u64);
        let player_delta = reader.read_ivarint()?;
        let player_id = decode_player(prev_player, player_delta)?;
        match token {
            TOKEN_SINGLE => {
                let payload = read_payload(&mut reader)?;
                inputs.push(entry_from_payload(tick, player_id, payload));
                last_payload[usize::from(player_id)] = Some(payload);
                prev_tick = tick;
                singles += 1;
            }
            TOKEN_RUN => {
                let payload = read_payload(&mut reader)?;
                let run_len = reader.read_uvarint()?;
                if run_len < 2 {
                    return Err(corrupt("RLE run length must be at least 2"));
                }
                let remaining = (input_count - inputs.len()) as u64;
                if run_len > remaining {
                    return Err(corrupt("RLE run exceeds declared input count"));
                }
                let stride = reader.read_ivarint()?;
                let run_len_usize =
                    usize::try_from(run_len).map_err(|_| corrupt("RLE run length overflow"))?;
                let mut run_tick = tick;
                for step in 0..run_len_usize {
                    if step > 0 {
                        run_tick = run_tick.wrapping_add(stride as u64);
                    }
                    inputs.push(entry_from_payload(run_tick, player_id, payload));
                }
                last_payload[usize::from(player_id)] = Some(payload);
                prev_tick = run_tick;
                runs += 1;
            }
            TOKEN_LAST_PAYLOAD => {
                let payload = last_payload[usize::from(player_id)]
                    .ok_or_else(|| corrupt("payload reference before first row for player"))?;
                inputs.push(entry_from_payload(tick, player_id, payload));
                prev_tick = tick;
                singles += 1;
            }
            _ => return Err(corrupt("unknown input entry token")),
        }
        prev_player = player_id;
    }

    let checkpoint_count = reader.read_count(MAX_CHECKPOINTS, "expected_checkpoints")?;
    let mut expected_checkpoints = Vec::with_capacity(checkpoint_count.min(MAX_PREALLOC));
    let mut checkpoint_tick = 0_u64;
    for _ in 0..checkpoint_count {
        let delta = reader.read_ivarint()?;
        checkpoint_tick = checkpoint_tick.wrapping_add(delta as u64);
        let hash = reader.read_string()?;
        expected_checkpoints.push(ReplayCheckpoint {
            tick: checkpoint_tick,
            hash,
        });
    }

    let violation_count = reader.read_count(MAX_VIOLATIONS, "expected_violations")?;
    let mut expected_violations = Vec::with_capacity(violation_count.min(MAX_PREALLOC));
    for _ in 0..violation_count {
        expected_violations.push(reader.read_string()?);
    }

    if reader.remaining() != 0 {
        return Err(corrupt("trailing bytes after replay delta payload"));
    }

    Ok(DecodedDelta {
        log: ReplayLogV2 {
            format_version,
            engine_version,
            blueprint,
            spec_hash,
            script_hashes,
            level_id,
            seed,
            tick_hz,
            total_ticks,
            hold_mode,
            inputs,
            expected_checkpoints,
            expected_violations,
        },
        runs,
        singles,
    })
}

/// Decodes a player id from its delta relative to the previous entry.
fn decode_player(prev: u8, delta: i64) -> Result<u8, SimError> {
    let value = i64::from(prev)
        .checked_add(delta)
        .ok_or_else(|| corrupt("player id delta overflow"))?;
    u8::try_from(value).map_err(|_| corrupt("decoded player_id out of u8 range"))
}

/// Rebuilds an input row from a tick, player id, and payload.
fn entry_from_payload(tick: u64, player_id: u8, payload: Payload) -> ReplayInputEntryV2 {
    ReplayInputEntryV2 {
        tick,
        player_id,
        move_x: payload.move_x,
        move_y: payload.move_y,
        aim_x: payload.aim_x,
        aim_y: payload.aim_y,
        action_bits: payload.action_bits,
    }
}

/// Returns a consistently prefixed [`SimError::InvalidReplay`].
fn corrupt(message: &str) -> SimError {
    SimError::InvalidReplay(format!("replay delta: {message}"))
}

/// Appends an unsigned LEB128 varint.
fn put_uvarint(out: &mut Vec<u8>, mut value: u64) {
    while value >= 0x80 {
        out.push((value as u8 & 0x7f) | 0x80);
        value >>= 7;
    }
    out.push(value as u8);
}

/// Appends a zigzag-encoded signed LEB128 varint.
fn put_ivarint(out: &mut Vec<u8>, value: i64) {
    put_uvarint(out, zigzag_encode(value));
}

/// Maps a signed integer into unsigned space where small magnitudes stay small.
const fn zigzag_encode(value: i64) -> u64 {
    ((value << 1) ^ (value >> 63)) as u64
}

/// Inverts [`zigzag_encode`].
const fn zigzag_decode(value: u64) -> i64 {
    ((value >> 1) as i64) ^ -((value & 1) as i64)
}

/// Appends a length-prefixed UTF-8 string.
fn put_string(out: &mut Vec<u8>, value: &str) {
    put_uvarint(out, value.len() as u64);
    out.extend_from_slice(value.as_bytes());
}

/// Bounds-checked binary reader over a byte slice.
struct Reader<'a> {
    bytes: &'a [u8],
    pos: usize,
}

impl<'a> Reader<'a> {
    /// Creates a reader positioned at the start of `bytes`.
    const fn new(bytes: &'a [u8]) -> Self {
        Self { bytes, pos: 0 }
    }

    /// Returns the number of unread bytes.
    fn remaining(&self) -> usize {
        self.bytes.len() - self.pos
    }

    /// Reads exactly `len` bytes or fails with a truncation error.
    fn read_exact(&mut self, len: usize) -> Result<&'a [u8], SimError> {
        if len > self.remaining() {
            return Err(corrupt("unexpected end of replay delta"));
        }
        let slice = &self.bytes[self.pos..self.pos + len];
        self.pos += len;
        Ok(slice)
    }

    /// Reads a single byte or fails with a truncation error.
    fn read_u8(&mut self) -> Result<u8, SimError> {
        Ok(self.read_exact(1)?[0])
    }

    /// Reads a canonical unsigned LEB128 varint of at most 10 bytes.
    fn read_uvarint(&mut self) -> Result<u64, SimError> {
        let mut result = 0_u64;
        let mut shift = 0_u32;
        for index in 0..10_u32 {
            let byte = self.read_u8()?;
            let low = u64::from(byte & 0x7f);
            if index == 9 && low > 1 {
                return Err(corrupt("varint overflow"));
            }
            if index > 0 && byte == 0 {
                return Err(corrupt("non-canonical varint"));
            }
            result |= low << shift;
            if byte & 0x80 == 0 {
                return Ok(result);
            }
            shift += 7;
        }
        Err(corrupt("overlong varint"))
    }

    /// Reads a zigzag-encoded signed varint.
    fn read_ivarint(&mut self) -> Result<i64, SimError> {
        Ok(zigzag_decode(self.read_uvarint()?))
    }

    /// Reads a bounded item count, rejecting counts above the per-field limit.
    fn read_count(&mut self, max: usize, field: &str) -> Result<usize, SimError> {
        let raw = self.read_uvarint()?;
        if raw > max as u64 {
            return Err(corrupt(&format!("{field} count {raw} exceeds limit {max}")));
        }
        usize::try_from(raw).map_err(|_| corrupt("decoded count overflow"))
    }

    /// Reads a length-prefixed UTF-8 string within the codec string limit.
    fn read_string(&mut self) -> Result<String, SimError> {
        let raw = self.read_uvarint()?;
        if raw > MAX_STRING_BYTES as u64 {
            return Err(corrupt("string length exceeds limit"));
        }
        let len = usize::try_from(raw).map_err(|_| corrupt("string length overflow"))?;
        let slice = self.read_exact(len)?;
        std::str::from_utf8(slice)
            .map(str::to_owned)
            .map_err(|_| corrupt("string is not valid UTF-8"))
    }

    /// Reads a signed 8-bit zigzag varint.
    fn read_i8(&mut self) -> Result<i8, SimError> {
        let value = self.read_ivarint()?;
        i8::try_from(value).map_err(|_| corrupt("decoded i8 field out of range"))
    }

    /// Reads a signed 16-bit zigzag varint.
    fn read_i16(&mut self) -> Result<i16, SimError> {
        let value = self.read_ivarint()?;
        i16::try_from(value).map_err(|_| corrupt("decoded i16 field out of range"))
    }
}
