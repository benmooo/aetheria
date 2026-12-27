use aetheria_net::{
    MAX_SNAPSHOT_DELTA_BYTES, NetError, NetSnapshotDelta, SNAPSHOT_DELTA_MAGIC,
    SNAPSHOT_DELTA_VERSION, SnapshotCatchupFrame, decode_snapshot_delta, encode_snapshot_delta,
};

const HEADER_LEN: usize = 84;
const SCHEMA_HASH: [u8; 32] = [0x5A; 32];
const OP_COPY: u8 = 0;
const OP_INSERT: u8 = 1;

struct SplitMix64(u64);

impl SplitMix64 {
    fn next_u64(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }

    fn bytes(&mut self, len: usize) -> Vec<u8> {
        (0..len).map(|_| self.next_u64() as u8).collect()
    }
}

fn assert_roundtrip(base: &[u8], target: &[u8]) {
    let encoded = encode_snapshot_delta(base, target).expect("encode delta");
    let again = NetSnapshotDelta::encode(base, target).expect("encode delta via struct");
    assert_eq!(encoded, again, "delta encoding must be deterministic");
    let decoded = decode_snapshot_delta(base, &encoded).expect("decode delta");
    assert_eq!(decoded, target, "delta roundtrip mismatch");
    let decoded_struct = NetSnapshotDelta::decode(base, &encoded).expect("decode via struct");
    assert_eq!(decoded_struct, target);
}

#[test]
fn snapshot_delta_roundtrips_losslessly() {
    let mut rng = SplitMix64(0xD3A7_A001);

    // Empty combinations.
    assert_roundtrip(b"", b"");
    assert_roundtrip(b"", b"abc");
    assert_roundtrip(b"abc", b"");
    assert_roundtrip(&[], &[]);

    // Explicit edit shapes.
    assert_roundtrip(b"hello world", b"hello world");
    assert_roundtrip(b"hello world", b"hello world!");
    assert_roundtrip(b"hello world!", b"hello world");
    assert_roundtrip(b"hello world", b"hello brave world");
    assert_roundtrip(b"hello brave world", b"hello world");
    assert_roundtrip(b"abcdef", b"abXYef");
    assert_roundtrip(b"abcdef", b"bcdef");
    assert_roundtrip(b"abcdef", b"abcde");
    assert_roundtrip(b"abcdef", b"abc");
    assert_roundtrip(b"abc", b"abcabcabc");
    assert_roundtrip(b"abcabcabc", b"abc");
    assert_roundtrip(&[0u8; 512], &[0u8; 512]);
    assert_roundtrip(&[7u8; 300], &[7u8; 301]);
    assert_roundtrip(&[7u8; 301], &[7u8; 300]);

    // All byte values and long repeated runs.
    let all_bytes: Vec<u8> = (0..=255u8).collect();
    assert_roundtrip(&all_bytes, &all_bytes);
    let mut inserted = all_bytes.clone();
    inserted.splice(100..100, [0xDE, 0xAD, 0xBE, 0xEF]);
    assert_roundtrip(&all_bytes, &inserted);
    assert_roundtrip(&inserted, &all_bytes);

    // Deterministic pseudo-random snapshot pairs with small deterministic edits.
    for case in 0..16u64 {
        let len = 64 + (case as usize * 37) % 2048;
        let base = rng.bytes(len);
        assert_roundtrip(&base, &base);

        let mut middle = base.clone();
        let pos = (rng.next_u64() as usize) % middle.len();
        let span = (middle.len() - pos).min(1 + (rng.next_u64() as usize) % 23);
        for byte in &mut middle[pos..pos + span] {
            *byte ^= 0x5A;
        }
        assert_roundtrip(&base, &middle);

        let mut appended = base.clone();
        appended.extend_from_slice(&rng.bytes(1 + (case as usize % 29)));
        assert_roundtrip(&base, &appended);

        let cut = 1 + (rng.next_u64() as usize) % base.len().min(97);
        assert_roundtrip(&base, &base[..base.len() - cut]);

        let mut both = base.clone();
        let del_pos = (rng.next_u64() as usize) % both.len();
        let del_len = (both.len() - del_pos).min(1 + (rng.next_u64() as usize) % 19);
        both.drain(del_pos..del_pos + del_len);
        let ins_pos = (rng.next_u64() as usize) % (both.len() + 1);
        let extra_len = 1 + (rng.next_u64() as usize) % 31;
        let extra = rng.bytes(extra_len);
        both.splice(ins_pos..ins_pos, extra);
        assert_roundtrip(&base, &both);
    }
}

#[test]
fn snapshot_delta_is_deterministic_and_compact() {
    let mut rng = SplitMix64(0xC0A9_C7ED);
    let base = rng.bytes(4096);
    let mut target = base.clone();
    for byte in &mut target[2000..2008] {
        *byte ^= 0xA5;
    }

    let delta_a = encode_snapshot_delta(&base, &target).expect("encode edited delta");
    let delta_b = encode_snapshot_delta(&base, &target).expect("encode edited delta again");
    assert_eq!(delta_a, delta_b);
    assert!(
        delta_a.len() < target.len() / 8,
        "small edit delta {} should be far smaller than target {}",
        delta_a.len(),
        target.len()
    );
    assert_eq!(
        decode_snapshot_delta(&base, &delta_a).expect("decode edited delta"),
        target
    );

    let identical = encode_snapshot_delta(&base, &base).expect("encode identical delta");
    let identical_again = encode_snapshot_delta(&base, &base).expect("encode identical again");
    assert_eq!(identical, identical_again);
    assert!(
        identical.len() <= 128,
        "identical snapshot delta should be tiny, got {} bytes",
        identical.len()
    );
    assert_eq!(decode_snapshot_delta(&base, &identical).unwrap(), base);

    let empty = encode_snapshot_delta(b"", b"").expect("encode empty delta");
    assert_eq!(decode_snapshot_delta(b"", &empty).unwrap(), b"");
}

#[test]
fn snapshot_delta_rejects_corruption_and_truncation() {
    let mut rng = SplitMix64(0xBAD5_1A7A);
    let base = rng.bytes(512);
    let mut target = base.clone();
    target.splice(100..100, [1, 2, 3, 4, 5, 6]);
    target[300] ^= 0xFF;

    let encoded = encode_snapshot_delta(&base, &target).expect("encode delta");
    assert_eq!(&encoded[..4], &SNAPSHOT_DELTA_MAGIC);

    // Every truncation is rejected.
    for len in 0..encoded.len() {
        assert!(
            decode_snapshot_delta(&base, &encoded[..len]).is_err(),
            "truncated delta of {len} bytes must fail"
        );
    }

    // Trailing garbage is rejected.
    let mut trailing = encoded.clone();
    trailing.push(0x42);
    assert!(decode_snapshot_delta(&base, &trailing).is_err());

    // Every single-byte bit flip in header, ops, or footer is rejected.
    for idx in 0..encoded.len() {
        let mut corrupted = encoded.clone();
        corrupted[idx] ^= 0x01;
        assert!(
            decode_snapshot_delta(&base, &corrupted).is_err(),
            "bit flip at byte {idx} must fail"
        );
    }

    // Bad magic, version, and flags return errors (version is classified).
    let mut bad_magic = encoded.clone();
    bad_magic[0] = b'X';
    assert!(matches!(
        decode_snapshot_delta(&base, &bad_magic),
        Err(NetError::Codec(_))
    ));

    let mut bad_version = encoded.clone();
    bad_version[4..6].copy_from_slice(&(SNAPSHOT_DELTA_VERSION + 1).to_le_bytes());
    assert!(matches!(
        decode_snapshot_delta(&base, &bad_version),
        Err(NetError::UnsupportedVersion { actual, expected })
            if actual == SNAPSHOT_DELTA_VERSION + 1 && expected == SNAPSHOT_DELTA_VERSION
    ));

    let mut bad_flags = encoded.clone();
    bad_flags[6..8].copy_from_slice(&1u16.to_le_bytes());
    assert!(decode_snapshot_delta(&base, &bad_flags).is_err());

    // Wrong base bytes (same length and different length) are rejected.
    let mut wrong_base = base.clone();
    wrong_base[0] ^= 0x80;
    assert!(decode_snapshot_delta(&wrong_base, &encoded).is_err());
    let mut shorter_base = base.clone();
    shorter_base.pop();
    assert!(decode_snapshot_delta(&shorter_base, &encoded).is_err());
    let mut longer_base = base.clone();
    longer_base.push(0);
    assert!(decode_snapshot_delta(&longer_base, &encoded).is_err());
}

fn forge_delta(
    base: &[u8],
    declared_base_len: u32,
    declared_target_len: u32,
    flags: u16,
    target_hash: [u8; 32],
    ops: &[u8],
) -> Vec<u8> {
    let mut out = Vec::new();
    out.extend_from_slice(&SNAPSHOT_DELTA_MAGIC);
    out.extend_from_slice(&SNAPSHOT_DELTA_VERSION.to_le_bytes());
    out.extend_from_slice(&flags.to_le_bytes());
    out.extend_from_slice(&declared_base_len.to_le_bytes());
    out.extend_from_slice(&declared_target_len.to_le_bytes());
    out.extend_from_slice(blake3::hash(base).as_bytes());
    out.extend_from_slice(&target_hash);
    out.extend_from_slice(&(ops.len() as u32).to_le_bytes());
    out.extend_from_slice(ops);
    let footer = blake3::hash(&out);
    out.extend_from_slice(footer.as_bytes());
    assert_eq!(out.len(), HEADER_LEN + ops.len() + 32);
    out
}

fn copy_op(offset: u32, len: u32) -> Vec<u8> {
    let mut ops = vec![OP_COPY];
    ops.extend_from_slice(&offset.to_le_bytes());
    ops.extend_from_slice(&len.to_le_bytes());
    ops
}

fn insert_op(bytes: &[u8]) -> Vec<u8> {
    let mut ops = vec![OP_INSERT];
    ops.extend_from_slice(&(bytes.len() as u32).to_le_bytes());
    ops.extend_from_slice(bytes);
    ops
}

#[test]
fn snapshot_delta_rejects_forged_invalid_ops_and_lengths() {
    let base = b"abcdefghijklmnopqrstuvwxyz".to_vec();
    let target = b"abcXYZdefghijklmnopqrstuvwxyz".to_vec();
    let good_hash = *blake3::hash(&target).as_bytes();

    let mut good_ops = copy_op(0, 3);
    good_ops.extend_from_slice(&insert_op(b"XYZ"));
    good_ops.extend_from_slice(&copy_op(3, 23));
    let good = forge_delta(
        &base,
        base.len() as u32,
        target.len() as u32,
        0,
        good_hash,
        &good_ops,
    );
    assert_eq!(decode_snapshot_delta(&base, &good).unwrap(), target);

    // Declared length guards.
    let forged = forge_delta(
        &base,
        base.len() as u32 + 1,
        target.len() as u32,
        0,
        good_hash,
        &good_ops,
    );
    assert!(decode_snapshot_delta(&base, &forged).is_err());

    let too_long = (MAX_SNAPSHOT_DELTA_BYTES + 1) as u32;
    let forged = forge_delta(&base, base.len() as u32, too_long, 0, good_hash, &good_ops);
    assert!(decode_snapshot_delta(&base, &forged).is_err());
    let forged = forge_delta(
        &base,
        too_long,
        target.len() as u32,
        0,
        good_hash,
        &good_ops,
    );
    assert!(decode_snapshot_delta(&base, &forged).is_err());
    let forged = forge_delta(
        &base,
        base.len() as u32,
        target.len() as u32,
        1,
        good_hash,
        &good_ops,
    );
    assert!(decode_snapshot_delta(&base, &forged).is_err());

    // Unknown opcode.
    let forged = forge_delta(
        &base,
        base.len() as u32,
        target.len() as u32,
        0,
        good_hash,
        &[0xFF],
    );
    assert!(decode_snapshot_delta(&base, &forged).is_err());

    // Truncated copy op headers.
    let forged = forge_delta(
        &base,
        base.len() as u32,
        target.len() as u32,
        0,
        good_hash,
        &[OP_COPY],
    );
    assert!(decode_snapshot_delta(&base, &forged).is_err());
    let forged = forge_delta(
        &base,
        base.len() as u32,
        target.len() as u32,
        0,
        good_hash,
        &[OP_COPY, 0, 0, 0, 0],
    );
    assert!(decode_snapshot_delta(&base, &forged).is_err());

    // Copy range out of base bounds, overflow, and exceeding target length.
    let forged = forge_delta(
        &base,
        base.len() as u32,
        target.len() as u32,
        0,
        good_hash,
        &copy_op(base.len() as u32, 1),
    );
    assert!(decode_snapshot_delta(&base, &forged).is_err());
    let forged = forge_delta(
        &base,
        base.len() as u32,
        target.len() as u32,
        0,
        good_hash,
        &copy_op(u32::MAX, 2),
    );
    assert!(decode_snapshot_delta(&base, &forged).is_err());
    let forged = forge_delta(
        &base,
        base.len() as u32,
        target.len() as u32,
        0,
        good_hash,
        &copy_op(0, target.len() as u32 + 1),
    );
    assert!(decode_snapshot_delta(&base, &forged).is_err());

    // Truncated insert header, insert overrun, and insert exceeding target length.
    let forged = forge_delta(
        &base,
        base.len() as u32,
        target.len() as u32,
        0,
        good_hash,
        &[OP_INSERT],
    );
    assert!(decode_snapshot_delta(&base, &forged).is_err());
    let forged = forge_delta(
        &base,
        base.len() as u32,
        target.len() as u32,
        0,
        good_hash,
        &[OP_INSERT, 4, 0, 0, 0, 1, 2],
    );
    assert!(decode_snapshot_delta(&base, &forged).is_err());
    let forged = forge_delta(
        &base,
        base.len() as u32,
        target.len() as u32,
        0,
        good_hash,
        &insert_op(&[0u8; 32]),
    );
    assert!(decode_snapshot_delta(&base, &forged).is_err());

    // Output length shorter than declared target length.
    let forged = forge_delta(
        &base,
        base.len() as u32,
        target.len() as u32 + 1,
        0,
        good_hash,
        &good_ops,
    );
    assert!(decode_snapshot_delta(&base, &forged).is_err());

    // Valid ops but wrong target hash.
    let wrong_hash = [0u8; 32];
    let forged = forge_delta(
        &base,
        base.len() as u32,
        target.len() as u32,
        0,
        wrong_hash,
        &good_ops,
    );
    assert!(decode_snapshot_delta(&base, &forged).is_err());

    // ops_len mismatches relative to actual buffer length are rejected.
    let mut bad_ops_len = good.clone();
    bad_ops_len[80..84].copy_from_slice(&((good_ops.len() as u32) + 1).to_le_bytes());
    assert!(decode_snapshot_delta(&base, &bad_ops_len).is_err());
    let mut short_ops_len = good;
    short_ops_len[80..84].copy_from_slice(&((good_ops.len() as u32) - 1).to_le_bytes());
    assert!(decode_snapshot_delta(&base, &short_ops_len).is_err());
}

#[test]
fn snapshot_delta_rejects_oversized_inputs() {
    let oversized = vec![0u8; MAX_SNAPSHOT_DELTA_BYTES + 1];
    assert!(encode_snapshot_delta(&oversized, b"").is_err());
    assert!(encode_snapshot_delta(b"", &oversized).is_err());
    assert!(decode_snapshot_delta(b"", &oversized).is_err());
}

#[test]
fn snapshot_delta_composes_with_catchup_frames() {
    let mut old_snapshot = b"tick=120;players=4;positions=[1,2,3,4];pad=".to_vec();
    old_snapshot.extend(std::iter::repeat_n(b'A', 512));
    let mut new_snapshot = old_snapshot.clone();
    let tail = new_snapshot.len() - 8;
    new_snapshot[tail..].copy_from_slice(b"PAD=180;");
    new_snapshot.extend_from_slice(b";events=B");

    let old_frame = SnapshotCatchupFrame::new(120, old_snapshot.clone(), SCHEMA_HASH);
    let old_encoded = old_frame.encode_bytes().expect("encode old frame");
    let old_decoded = SnapshotCatchupFrame::decode_bytes(&old_encoded).expect("decode old frame");
    assert!(old_decoded.verify_integrity());

    let delta = encode_snapshot_delta(&old_decoded.snapshot_bytes, &new_snapshot)
        .expect("encode snapshot delta");
    let restored =
        decode_snapshot_delta(&old_decoded.snapshot_bytes, &delta).expect("decode snapshot delta");
    assert_eq!(restored, new_snapshot);

    let new_frame = SnapshotCatchupFrame::new(180, restored, SCHEMA_HASH);
    assert!(new_frame.verify_integrity());
    let new_encoded = new_frame.encode_bytes().expect("encode new frame");
    let new_decoded = SnapshotCatchupFrame::decode_bytes(&new_encoded).expect("decode new frame");
    assert_eq!(new_decoded.snapshot_bytes, new_snapshot);
    assert_eq!(new_decoded.state_hash, new_frame.state_hash);
    assert_eq!(new_decoded.tick, 180);
    assert!(delta.len() < new_snapshot.len());
}
