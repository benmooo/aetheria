use aetheria_math::{StateHash, StateHasher};
use aetheria_net::{ChecksumDeltaRecord, NetTelemetry, NetTelemetrySnapshot};

fn hash_u64(v: u64) -> StateHash {
    let mut h = StateHasher::new();
    h.update_u64(v);
    h.finalize()
}

#[test]
fn telemetry_records_packets_rtt_rollbacks_and_snapshot_deterministically() {
    let mut tel = NetTelemetry::new();
    let empty = tel.snapshot();
    assert_eq!(empty.packets_sent, 0);
    assert_eq!(empty.packets_recv, 0);
    assert_eq!(empty.min_rtt_ms, None);
    assert_eq!(empty.avg_rtt_ms, None);
    assert_eq!(empty.avg_rtt_us, None);
    assert_eq!(empty.avg_jitter_ms, None);

    tel.record_packet_sent(64);
    tel.record_packet_sent(128);
    tel.record_packet_recv(96);

    tel.record_rtt_ms(20);
    let after_one_rtt = tel.snapshot();
    assert_eq!(after_one_rtt.min_rtt_ms, Some(20));
    assert_eq!(after_one_rtt.max_rtt_ms, Some(20));
    assert_eq!(after_one_rtt.last_rtt_ms, Some(20));
    assert_eq!(after_one_rtt.avg_rtt_ms, Some(20));
    assert_eq!(after_one_rtt.avg_rtt_us, Some(20_000));
    assert_eq!(after_one_rtt.avg_jitter_ms, None);

    tel.record_rtt_ms(30); // delta = 10
    tel.record_rtt_ms(25); // delta = 5 -> sum jitter = 15, count = 2 -> avg_jitter = 7
    tel.record_rollback(2);
    tel.record_rollback(5);
    tel.record_rollback(1);

    let snap = tel.snapshot();
    assert_eq!(snap.packets_sent, 2);
    assert_eq!(snap.bytes_sent, 192);
    assert_eq!(snap.packets_recv, 1);
    assert_eq!(snap.bytes_recv, 96);
    assert_eq!(snap.rtt_samples, 3);
    assert_eq!(snap.min_rtt_ms, Some(20));
    assert_eq!(snap.max_rtt_ms, Some(30));
    assert_eq!(snap.last_rtt_ms, Some(25));
    assert_eq!(snap.avg_rtt_ms, Some(25));
    assert_eq!(snap.avg_rtt_us, Some(25_000));
    assert_eq!(snap.avg_jitter_ms, Some(7));
    assert_eq!(snap.rollbacks_recorded, 3);
    assert_eq!(snap.total_rollback_depth, 8);
    assert_eq!(snap.max_rollback_depth, 5);

    // Postcard & JSON round-trip on snapshot.
    let bytes = postcard::to_allocvec(&snap).expect("encode snapshot");
    let decoded: NetTelemetrySnapshot = postcard::from_bytes(&bytes).expect("decode snapshot");
    assert_eq!(decoded, snap);

    let json = serde_json::to_string(&snap).expect("json encode");
    let from_json: NetTelemetrySnapshot = serde_json::from_str(&json).expect("json decode");
    assert_eq!(from_json, snap);
}

#[test]
fn telemetry_checksum_delta_and_bounded_history() {
    let mut tel = NetTelemetry::with_max_delta_history(2);
    let h1 = hash_u64(1);
    let h2 = StateHash::from_bytes({
        let mut b = *h1.as_bytes();
        b[0] ^= 0b0000_0101; // 2 bits differ
        b[31] ^= 0b1000_0000; // 1 bit differs
        b
    });
    let h3 = hash_u64(3);

    // Equal hashes yield None and increment matched count.
    assert_eq!(tel.frame_checksum_delta(10, h1, h1), None);

    // Diverging hashes yield Some(ChecksumDeltaRecord) with exact XOR & bit count.
    let delta: ChecksumDeltaRecord = tel
        .frame_checksum_delta(20, h1, h2)
        .expect("expected checksum delta");
    assert_eq!(delta.tick, 20);
    assert_eq!(delta.local_hash, h1);
    assert_eq!(delta.remote_hash, h2);
    assert_eq!(delta.differing_bits, 3);
    assert_eq!(delta.xor_delta[0], 0b0000_0101);
    assert_eq!(delta.xor_delta[31], 0b1000_0000);
    assert!(delta.xor_delta[1..31].iter().all(|&b| b == 0));

    // Push two more mismatches; history capacity 2 retains ticks 30 and 40 only.
    assert!(tel.frame_checksum_delta(30, h1, h3).is_some());
    assert!(tel.frame_checksum_delta(40, h2, h3).is_some());

    let snap = tel.snapshot();
    assert_eq!(snap.checksums_compared, 4);
    assert_eq!(snap.checksums_matched, 1);
    assert_eq!(snap.checksums_mismatched, 3);
    assert_eq!(snap.recent_deltas.len(), 2);
    assert_eq!(snap.recent_deltas[0].tick, 30);
    assert_eq!(snap.recent_deltas[1].tick, 40);

    // Reset clears counters while preserving bounded history cap.
    tel.reset();
    let reset_snap = tel.snapshot();
    assert_eq!(reset_snap.checksums_compared, 0);
    assert!(reset_snap.recent_deltas.is_empty());

    assert!(tel.frame_checksum_delta(1, h1, h3).is_some());
    assert!(tel.frame_checksum_delta(2, h1, h3).is_some());
    assert!(tel.frame_checksum_delta(3, h1, h3).is_some());
    assert_eq!(tel.snapshot().recent_deltas.len(), 2);
}
