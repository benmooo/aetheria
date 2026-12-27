use std::collections::BTreeMap;

use aetheria_sim::{
    HoldMode, ReplayCheckpoint, ReplayDeltaCodec, ReplayInputEntryV2, ReplayLog, ReplayLogV2,
    decode_replay_delta, encode_replay_delta,
};

fn entry(
    tick: u64,
    player_id: u8,
    move_x: i8,
    move_y: i8,
    aim_x: i16,
    aim_y: i16,
    action_bits: u32,
) -> ReplayInputEntryV2 {
    ReplayInputEntryV2 {
        tick,
        player_id,
        move_x,
        move_y,
        aim_x,
        aim_y,
        action_bits,
    }
}

fn metadata_log() -> ReplayLogV2 {
    let mut script_hashes = BTreeMap::new();
    script_hashes.insert("movement".to_string(), "aaaa".to_string());
    script_hashes.insert("weapons".to_string(), "bbbb".to_string());
    ReplayLogV2 {
        format_version: 2,
        engine_version: "0.1.0".to_string(),
        blueprint: "aetheria-blueprint@0.1".to_string(),
        spec_hash: "0123456789abcdef".to_string(),
        script_hashes,
        level_id: "level-01".to_string(),
        seed: 0xdead_beef_cafe_babe,
        tick_hz: 60,
        total_ticks: 10_000,
        hold_mode: HoldMode::HoldLast,
        inputs: Vec::new(),
        expected_checkpoints: vec![
            ReplayCheckpoint {
                tick: 60,
                hash: "aa".repeat(32),
            },
            ReplayCheckpoint {
                tick: 10_000,
                hash: "bb".repeat(32),
            },
        ],
        expected_violations: vec!["NO_DUPLICATE_SPAWN".to_string(), "BOUNDS_OK".to_string()],
    }
}

#[test]
fn round_trip_empty_and_minimal_logs() {
    let default_log = ReplayLogV2::default();
    let bytes = encode_replay_delta(&default_log).expect("encode default");
    assert_eq!(&bytes[..4], &ReplayDeltaCodec::magic());
    assert_eq!(
        decode_replay_delta(&bytes).expect("decode default"),
        default_log
    );

    for hold_mode in [HoldMode::HoldLast, HoldMode::Neutral] {
        let log = ReplayLogV2 {
            hold_mode,
            ..ReplayLogV2::default()
        };
        let bytes = ReplayDeltaCodec::encode(&log).expect("encode minimal");
        let decoded = ReplayDeltaCodec::decode(&bytes).expect("decode minimal");
        assert_eq!(decoded, log);
    }
}

#[test]
fn round_trip_all_metadata_fields() {
    let log = metadata_log();
    let encoded = encode_replay_delta(&log).expect("encode");
    let decoded = decode_replay_delta(&encoded).expect("decode");
    assert_eq!(decoded, log);
    assert_eq!(decoded.format_version, 2);
    assert_eq!(decoded.engine_version, log.engine_version);
    assert_eq!(decoded.blueprint, log.blueprint);
    assert_eq!(decoded.spec_hash, log.spec_hash);
    assert_eq!(decoded.script_hashes, log.script_hashes);
    assert_eq!(decoded.level_id, log.level_id);
    assert_eq!(decoded.seed, log.seed);
    assert_eq!(decoded.tick_hz, log.tick_hz);
    assert_eq!(decoded.total_ticks, log.total_ticks);
    assert_eq!(decoded.hold_mode, log.hold_mode);
    assert_eq!(decoded.expected_checkpoints, log.expected_checkpoints);
    assert_eq!(decoded.expected_violations, log.expected_violations);

    // Determinism: identical logs always produce identical bytes.
    let again = encode_replay_delta(&log).expect("encode again");
    assert_eq!(encoded, again);
}

#[test]
fn round_trip_populated_multiplayer_held_runs_and_compactness() {
    let mut inputs = Vec::new();
    // Long held run for player 0 (neutral movement, facing east).
    for tick in 0..3000_u64 {
        inputs.push(entry(tick, 0, 0, 0, 32767, 0, 0x0001));
    }
    // Sparse multi-player changes interleaved at selected ticks.
    for tick in (10..2900_u64).step_by(7) {
        let player = u8::try_from((tick / 7) % 4 + 1).expect("player fits u8");
        let dx = if tick % 2 == 0 { 1 } else { -1 };
        inputs.push(entry(tick, player, dx, 0, 1000, -1000, 0x0004));
        // Held run of 5 ticks for this player with constant movement.
        for step in 1..5_u64 {
            inputs.push(entry(tick + step, player, dx, 0, 1000, -1000, 0x0004));
        }
    }
    inputs.sort_by_key(|e| (e.tick, e.player_id));

    let log = ReplayLogV2 {
        total_ticks: 3000,
        inputs,
        expected_checkpoints: vec![
            ReplayCheckpoint {
                tick: 60,
                hash: "11".repeat(32),
            },
            ReplayCheckpoint {
                tick: 2999,
                hash: "22".repeat(32),
            },
        ],
        ..metadata_log()
    };

    let encoded = encode_replay_delta(&log).expect("encode");
    let encoded_again = encode_replay_delta(&log).expect("encode twice");
    assert_eq!(
        encoded, encoded_again,
        "encoding must be byte-deterministic"
    );

    let decoded = decode_replay_delta(&encoded).expect("decode");
    assert_eq!(decoded, log);

    let stats = ReplayDeltaCodec::encoded_stats(&encoded).expect("stats");
    assert_eq!(stats.encoded_bytes, encoded.len());
    assert_eq!(stats.input_count, log.inputs.len());
    assert!(stats.run_count > 0, "held input runs must use RLE");
    assert!(
        stats.single_count > 0,
        "sparse transitions must use single tokens"
    );

    let json = log.to_canonical_json().expect("json");
    let postcard_bytes = postcard::to_allocvec(&log).expect("postcard");
    let raw_entry_bytes = log.inputs.len() * 8;
    assert!(
        encoded.len() * 8 < json.len(),
        "delta encoding ({}) should be far smaller than canonical JSON ({})",
        encoded.len(),
        json.len()
    );
    assert!(
        encoded.len() < postcard_bytes.len(),
        "delta encoding ({}) should beat raw postcard ({})",
        encoded.len(),
        postcard_bytes.len()
    );
    assert!(
        encoded.len() < raw_entry_bytes,
        "delta encoding ({}) should be smaller than 8 bytes per input row ({raw_entry_bytes})",
        encoded.len()
    );
}

#[test]
fn long_held_run_collapses_tightly() {
    let inputs: Vec<ReplayInputEntryV2> = (0..4000_u64)
        .map(|tick| entry(tick, 3, 1, -1, -12345, 23456, 0x8000_0004))
        .collect();
    let log = ReplayLogV2 {
        total_ticks: 4000,
        inputs,
        ..ReplayLogV2::default()
    };
    let encoded = encode_replay_delta(&log).expect("encode");
    assert_eq!(decode_replay_delta(&encoded).expect("decode"), log);
    // One run token plus payload and header metadata: far below 8 bytes per entry.
    assert!(
        encoded.len() < 128,
        "held run encoded to {} bytes",
        encoded.len()
    );
}

#[test]
fn round_trip_extreme_values_and_arbitrary_order() {
    let mut inputs = Vec::new();
    // Extreme action bits, aim extremes, and all 256 player ids.
    for player in 0..=255_u16 {
        let player_id = u8::try_from(player).expect("fits u8");
        inputs.push(entry(
            u64::from(player) * 3,
            player_id,
            if player % 2 == 0 { 1 } else { -1 },
            if player % 3 == 0 { -1 } else { 1 },
            if player % 2 == 0 { i16::MAX } else { i16::MIN },
            if player % 2 == 0 { i16::MIN } else { i16::MAX },
            if player == 0 {
                u32::MAX
            } else {
                0xffff_ffff - u32::from(player)
            },
        ));
    }
    // Descending/out-of-order ticks, duplicate ticks, and u64::MAX ticks.
    inputs.push(entry(u64::MAX, 255, -1, 0, i16::MIN, i16::MAX, u32::MAX));
    inputs.push(entry(0, 2, 0, -1, 0, 0, 0x8000_0001));
    inputs.push(entry(u64::MAX - 1, 2, 0, -1, 0, 0, 0x8000_0001));
    inputs.push(entry(5, 7, 1, 1, 1, -1, 5));
    inputs.push(entry(5, 7, 1, 1, 1, -1, 5));

    let log = ReplayLogV2 {
        format_version: 7,
        engine_version: String::new(),
        blueprint: "bp with spaces & unicode ✓".to_string(),
        spec_hash: String::new(),
        script_hashes: BTreeMap::from([
            ("z".to_string(), "last".to_string()),
            ("a".to_string(), "first".to_string()),
        ]),
        level_id: "lvl/../weird".to_string(),
        seed: u64::MAX,
        tick_hz: u32::MAX,
        total_ticks: u64::MAX,
        hold_mode: HoldMode::Neutral,
        inputs,
        expected_checkpoints: vec![
            ReplayCheckpoint {
                tick: u64::MAX,
                hash: "zz".to_string(),
            },
            ReplayCheckpoint {
                tick: 0,
                hash: String::new(),
            },
            ReplayCheckpoint {
                tick: u64::MAX,
                hash: "dup".to_string(),
            },
        ],
        expected_violations: vec![
            String::new(),
            "VIOLATION_A".to_string(),
            "VIOLATION_A".to_string(),
        ],
    };

    let encoded = encode_replay_delta(&log).expect("encode extreme");
    let decoded = decode_replay_delta(&encoded).expect("decode extreme");
    assert_eq!(decoded, log);
    assert_eq!(decoded.format_version, 7);
    assert_eq!(decoded.hold_mode, HoldMode::Neutral);
    assert_eq!(decoded.inputs.len(), 261);
    assert_eq!(decoded.inputs[0].action_bits, u32::MAX);
    assert_eq!(decoded.inputs[255].action_bits, 0xffff_ff00);
    assert_eq!(decoded.inputs[256].tick, u64::MAX);
    assert_eq!(decoded.inputs[257].tick, 0);
}

#[test]
fn canonical_json_compatibility_round_trip() {
    // v2 log via canonical JSON -> codec -> exact v2 equality.
    let log = metadata_log();
    let json = log.to_canonical_json().expect("canonical json");
    let parsed = ReplayLogV2::from_json(&json).expect("parse v2 json");
    assert_eq!(parsed, log);
    let encoded = encode_replay_delta(&parsed).expect("encode");
    assert_eq!(decode_replay_delta(&encoded).expect("decode"), log);

    // Legacy v1 log JSON upcast to v2 -> codec -> exact v2 equality.
    let v1 = ReplayLog {
        seed: 42,
        total_ticks: 120,
        inputs: vec![aetheria_sim::ReplayInputEntry {
            tick: 3,
            player_id: 1,
            move_x: 1,
            move_y: 0,
            aim_x: 100,
            aim_y: -100,
            buttons: 0x0005,
        }],
        ..ReplayLog::default()
    };
    let v1_json = v1.to_canonical_json().expect("v1 json");
    let upcast = ReplayLogV2::from_json(&v1_json).expect("upcast v1 json");
    assert_eq!(upcast, ReplayLogV2::from_v1(&v1));
    let encoded_v1 = encode_replay_delta(&upcast).expect("encode v1-as-v2");
    assert_eq!(decode_replay_delta(&encoded_v1).expect("decode"), upcast);
}

/// Builds a tiny deterministic valid stream whose layout offsets are asserted below.
fn tiny_stream() -> Vec<u8> {
    let log = ReplayLogV2 {
        engine_version: "E".to_string(),
        blueprint: "B".to_string(),
        spec_hash: "S".to_string(),
        level_id: "L".to_string(),
        seed: 7,
        tick_hz: 60,
        total_ticks: 9,
        inputs: vec![entry(4, 1, 1, 0, 10, -10, 0x03)],
        ..ReplayLogV2::default()
    };
    let bytes = encode_replay_delta(&log).expect("encode tiny");
    // Header layout: magic(4) ver(2) flags(1) format_version(1) + four 2-byte
    // strings(8) + script_count(1) + seed(1) tick_hz(1) total_ticks(1) => 20,
    // then inputs_count at 20 and the first input token at 21.
    assert!(bytes.len() > 23);
    assert_eq!(&bytes[..4], b"AERD");
    assert_eq!(bytes[6], 0);
    assert_eq!(bytes[7], 2);
    assert_eq!(bytes[20], 1, "one input row");
    assert_eq!(bytes[21], 0, "single-entry token");
    bytes
}

#[test]
fn rejects_bad_magic_version_flags_and_tokens() {
    let valid = tiny_stream();

    let mut bad_magic = valid.clone();
    bad_magic[0] = b'X';
    assert!(decode_replay_delta(&bad_magic).is_err());

    let mut bad_version = valid.clone();
    bad_version[4] = 99;
    assert!(decode_replay_delta(&bad_version).is_err());

    let mut bad_flags = valid.clone();
    bad_flags[6] = 0x80;
    assert!(decode_replay_delta(&bad_flags).is_err());

    let mut bad_token = valid.clone();
    bad_token[21] = 0x7f;
    assert!(decode_replay_delta(&bad_token).is_err());

    let mut trailing = valid.clone();
    trailing.push(0);
    trailing.extend_from_slice(b"garbage");
    assert!(decode_replay_delta(&trailing).is_err());
}

#[test]
fn rejects_untrusted_lengths_and_varints() {
    // Declared input count far beyond the codec limit.
    let mut huge_count = tiny_stream();
    huge_count.splice(20..21, [0xff, 0xff, 0xff, 0xff, 0x0f]);
    assert!(decode_replay_delta(&huge_count).is_err());

    // Huge string length in the first metadata field (offset 8).
    let mut huge_string = tiny_stream();
    huge_string.splice(8..9, [0xff, 0xff, 0xff, 0xff, 0x07]);
    assert!(decode_replay_delta(&huge_string).is_err());

    // Overlong varint (more than 10 continuation bytes).
    let mut overlong = tiny_stream();
    overlong.splice(8..9, [0x80; 11]);
    assert!(decode_replay_delta(&overlong).is_err());

    // Non-canonical varint (`0x81 0x00` for value 1).
    let mut non_canonical = tiny_stream();
    non_canonical.splice(8..9, [0x81, 0x00]);
    assert!(decode_replay_delta(&non_canonical).is_err());

    // Invalid UTF-8 in a length-delimited string.
    let mut bad_utf8 = tiny_stream();
    bad_utf8[9] = 0xff;
    assert!(decode_replay_delta(&bad_utf8).is_err());
}

#[test]
fn rejects_every_truncation_without_panicking() {
    let valid = tiny_stream();
    for len in 0..valid.len() {
        let result = decode_replay_delta(&valid[..len]);
        assert!(
            result.is_err(),
            "truncated payload of {len} bytes must be rejected"
        );
    }
}

#[test]
fn rejects_corrupt_script_hash_and_run_lengths() {
    let mut log = metadata_log();
    log.inputs = vec![
        entry(0, 0, 1, 0, 5, 5, 1),
        entry(1, 0, 1, 0, 5, 5, 1),
        entry(2, 0, 1, 0, 5, 5, 1),
    ];
    let valid = encode_replay_delta(&log).expect("encode run log");
    assert_eq!(decode_replay_delta(&valid).expect("decode run log"), log);

    // Every truncation must fail cleanly.
    for len in 0..valid.len() {
        assert!(decode_replay_delta(&valid[..len]).is_err());
    }

    // Flip bytes across the payload; some flips are still valid encodings, but
    // none may panic, and at least one must be rejected as corrupt.
    let mut rejected = 0_usize;
    for index in 0..valid.len() {
        let mut corrupt = valid.clone();
        corrupt[index] ^= 0xff;
        if decode_replay_delta(&corrupt).is_err() {
            rejected += 1;
        }
    }
    assert!(rejected > valid.len() / 2);
}

#[test]
fn stats_reflect_runs_and_singles() {
    let log = ReplayLogV2 {
        inputs: vec![
            entry(0, 0, 0, 0, 0, 0, 1),
            entry(1, 0, 0, 0, 0, 0, 1),
            entry(2, 0, 0, 0, 0, 0, 1),
            entry(3, 0, 0, 0, 0, 0, 2),
        ],
        ..ReplayLogV2::default()
    };
    let encoded = encode_replay_delta(&log).expect("encode");
    let stats = ReplayDeltaCodec::encoded_stats(&encoded).expect("stats");
    assert_eq!(stats.input_count, 4);
    assert_eq!(stats.run_count, 1);
    assert_eq!(stats.single_count, 1);
    assert_eq!(stats.encoded_bytes, encoded.len());

    assert!(ReplayDeltaCodec::encoded_stats(b"bad").is_err());
}

#[test]
fn multiplayer_identical_payloads_round_trip_player_ids() {
    let inputs: Vec<ReplayInputEntryV2> = (0..20_u64)
        .flat_map(|tick| {
            [0_u8, 1_u8]
                .into_iter()
                .map(move |player_id| entry(tick + 1, player_id, 0, 0, 0, 0, 0))
        })
        .collect();
    let log = ReplayLogV2 {
        total_ticks: 20,
        inputs: inputs.clone(),
        ..ReplayLogV2::default()
    };

    let encoded = encode_replay_delta(&log).expect("encode");
    let decoded = decode_replay_delta(&encoded).expect("decode");
    assert_eq!(decoded, log);
    assert_eq!(decoded.inputs, inputs);
    for (decoded_row, expected) in decoded.inputs.iter().zip(&inputs) {
        assert_eq!(decoded_row.player_id, expected.player_id);
        assert_eq!(decoded_row.tick, expected.tick);
    }

    // No run token may span rows belonging to different players.
    let stats = ReplayDeltaCodec::encoded_stats(&encoded).expect("stats");
    assert_eq!(stats.input_count, inputs.len());
    assert_eq!(stats.run_count, 0, "cross-player rows must not form runs");
}

#[test]
fn same_player_constant_stride_runs_still_use_run_tokens() {
    let inputs: Vec<ReplayInputEntryV2> = (0..1000_u64)
        .map(|step| entry(5 + step * 3, 2, 1, -1, 1234, -4321, 0x0002_0004))
        .collect();
    let log = ReplayLogV2 {
        total_ticks: 5 + 999 * 3,
        inputs,
        ..ReplayLogV2::default()
    };

    let encoded = encode_replay_delta(&log).expect("encode");
    let decoded = decode_replay_delta(&encoded).expect("decode");
    assert_eq!(decoded, log);

    let stats = ReplayDeltaCodec::encoded_stats(&encoded).expect("stats");
    assert_eq!(stats.input_count, log.inputs.len());
    assert!(stats.run_count > 0, "same-player constant stride must RLE");
    assert!(
        encoded.len() < 128,
        "same-player run encoded to {} bytes",
        encoded.len()
    );
}
