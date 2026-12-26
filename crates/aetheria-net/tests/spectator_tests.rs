use aetheria_math::StateHash;
use aetheria_net::{
    MAX_SPECTATOR_BUFFERED_TICKS, SnapshotCatchupFrame, SpectatorSession, SpectatorStatus,
};

const SCHEMA_A: [u8; 32] = [0xAA; 32];
const SCHEMA_B: [u8; 32] = [0xBB; 32];

#[test]
fn catchup_frame_round_trip_and_integrity_checks() {
    let frame = SnapshotCatchupFrame::new(120, b"snapshot-payload-v1".to_vec(), SCHEMA_A);
    assert!(frame.verify_integrity());

    let encoded = frame.encode_bytes().unwrap();
    let decoded = SnapshotCatchupFrame::decode_bytes(&encoded).unwrap();
    assert_eq!(decoded, frame);
    assert!(decoded.verify_integrity());

    // Tampered snapshot bytes fail integrity check.
    let mut tampered = frame.clone();
    tampered.snapshot_bytes[0] ^= 0xFF;
    assert!(!tampered.verify_integrity());

    // Empty payload or zero hashes fail integrity check.
    let empty = SnapshotCatchupFrame::new(1, Vec::new(), SCHEMA_A);
    assert!(!empty.verify_integrity());

    let zero_schema = SnapshotCatchupFrame::new(1, vec![1, 2, 3], [0u8; 32]);
    assert!(!zero_schema.verify_integrity());

    let mut zero_hash = frame.clone();
    zero_hash.state_hash = StateHash::ZERO;
    assert!(!zero_hash.verify_integrity());

    // Invalid magic fails decode.
    assert!(SnapshotCatchupFrame::decode_bytes(b"NOPE1234").is_err());
    assert!(SnapshotCatchupFrame::decode_bytes(b"AE").is_err());
}

#[test]
fn spectator_starts_waiting_and_rejects_bad_snapshots() {
    let mut session = SpectatorSession::new();
    assert_eq!(session.status(), SpectatorStatus::WaitingForSnapshot);
    assert_eq!(session.current_tick(), 0);
    assert_eq!(session.target_tick(), 0);
    assert_eq!(session.buffered_tick_count(), 0);
    assert_eq!(session.advance_tick(), None);

    let frame = SnapshotCatchupFrame::new(50, b"state-50".to_vec(), SCHEMA_A);

    // Schema mismatch rejected.
    assert!(
        session
            .apply_catchup_frame(frame.clone(), SCHEMA_B)
            .is_err()
    );
    assert_eq!(session.status(), SpectatorStatus::WaitingForSnapshot);

    // Zero expected schema rejected.
    assert!(
        session
            .apply_catchup_frame(frame.clone(), [0u8; 32])
            .is_err()
    );
    assert_eq!(session.status(), SpectatorStatus::WaitingForSnapshot);

    // Tampered frame rejected.
    let mut bad = frame;
    bad.snapshot_bytes.push(99);
    assert!(session.apply_catchup_frame(bad, SCHEMA_A).is_err());
    assert_eq!(session.status(), SpectatorStatus::WaitingForSnapshot);
}

#[test]
fn spectator_catchup_replay_reaches_live_and_sorts_inputs() {
    let mut session = SpectatorSession::new();

    // Queue inputs arriving before the snapshot (including stale tick 9 and future ticks 11, 12).
    session.queue_confirmed_inputs(9, vec![(0, vec![0])]);
    session.queue_confirmed_inputs(12, vec![(1, vec![12]), (0, vec![2])]);
    session.queue_confirmed_inputs(11, vec![(2, vec![21]), (0, vec![1])]);
    assert_eq!(session.buffered_tick_count(), 3);

    let frame = SnapshotCatchupFrame::new(10, b"snap-10".to_vec(), SCHEMA_A);
    let snap_hash = frame.state_hash;
    session.apply_catchup_frame(frame, SCHEMA_A).unwrap();

    // Stale tick 9 pruned; ticks 11..=12 drive immediate CatchingUp state.
    assert_eq!(session.current_tick(), 10);
    assert_eq!(session.target_tick(), 12);
    assert_eq!(session.buffered_tick_count(), 2);
    assert_eq!(
        session.status(),
        SpectatorStatus::CatchingUp {
            current_tick: 10,
            target_tick: 12,
        }
    );

    // Matching snapshot checksum passes cleanly.
    assert_eq!(
        session.verify_checksum(10, snap_hash),
        SpectatorStatus::CatchingUp {
            current_tick: 10,
            target_tick: 12,
        }
    );

    // Advance tick 11 (inputs sorted by player_id).
    let (tick11, inputs11) = session.advance_tick().unwrap();
    assert_eq!(tick11, 11);
    assert_eq!(inputs11, vec![(0, vec![1]), (2, vec![21])]);
    assert_eq!(
        session.status(),
        SpectatorStatus::CatchingUp {
            current_tick: 11,
            target_tick: 12,
        }
    );

    // Advance tick 12 -> reaches Live!
    let (tick12, inputs12) = session.advance_tick().unwrap();
    assert_eq!(tick12, 12);
    assert_eq!(inputs12, vec![(0, vec![2]), (1, vec![12])]);
    assert_eq!(session.status(), SpectatorStatus::Live { tick: 12 });
    assert_eq!(session.buffered_tick_count(), 0);
    assert_eq!(session.advance_tick(), None);

    // Queuing a new tick transitions Live -> CatchingUp until consumed.
    session.queue_confirmed_inputs(13, vec![(0, vec![3])]);
    assert_eq!(
        session.status(),
        SpectatorStatus::CatchingUp {
            current_tick: 12,
            target_tick: 13,
        }
    );
    let (tick13, _) = session.advance_tick().unwrap();
    assert_eq!(tick13, 13);
    assert_eq!(session.status(), SpectatorStatus::Live { tick: 13 });
}

#[test]
fn spectator_detects_desync_and_recovers_with_fresh_snapshot() {
    let mut session = SpectatorSession::new();
    let snap = SnapshotCatchupFrame::new(20, b"snap-20".to_vec(), SCHEMA_A);
    session.apply_catchup_frame(snap, SCHEMA_A).unwrap();
    assert_eq!(session.status(), SpectatorStatus::Live { tick: 20 });

    let expected = StateHash::from(blake3::hash(b"expected-21"));
    let actual = StateHash::from(blake3::hash(b"actual-21"));
    session.queue_confirmed_inputs(21, vec![(0, vec![7])]);
    session.record_expected_checksum(21, expected);

    let (tick, _) = session.advance_tick().unwrap();
    assert_eq!(tick, 21);

    let status = session.verify_checksum(21, actual);
    assert_eq!(
        status,
        SpectatorStatus::Desynced {
            tick: 21,
            expected,
            actual,
        }
    );

    // Further advances halt while desynced.
    session.queue_confirmed_inputs(22, vec![(0, vec![8])]);
    assert_eq!(session.advance_tick(), None);

    // Applying a fresh valid snapshot recovers cleanly.
    let recovery = SnapshotCatchupFrame::new(25, b"snap-25".to_vec(), SCHEMA_A);
    session.apply_catchup_frame(recovery, SCHEMA_A).unwrap();
    assert_eq!(session.current_tick(), 25);
    assert_eq!(session.status(), SpectatorStatus::Live { tick: 25 });
    assert_eq!(session.buffered_tick_count(), 0);
}

#[test]
fn spectator_respects_bounded_buffer_cap() {
    let cap = 8usize;
    let mut session = SpectatorSession::with_max_buffered_ticks(cap);
    for tick in 1..=20u64 {
        session.queue_confirmed_inputs(tick, vec![(0, vec![tick as u8])]);
    }
    assert_eq!(session.buffered_tick_count(), cap);

    // Default buffer cap constant is non-zero and reasonable.
    const {
        assert!(MAX_SPECTATOR_BUFFERED_TICKS >= 256);
    }

    // After applying snapshot at tick 12, ticks 13..=20 remain buffered.
    let snap = SnapshotCatchupFrame::new(12, b"snap-12".to_vec(), SCHEMA_A);
    session.apply_catchup_frame(snap, SCHEMA_A).unwrap();
    assert_eq!(session.buffered_tick_count(), 8);

    // Additional inputs beyond cap are dropped until room opens.
    session.queue_confirmed_inputs(21, vec![(0, vec![21])]);
    assert_eq!(session.buffered_tick_count(), 8);
    assert_eq!(session.target_tick(), 20);
}
