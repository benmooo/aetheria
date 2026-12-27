//! Integration tests for deterministic `.apkg` asset packs and the asset server VFS.

use aetheria_math::StateHash;
use aetheria_spec::{
    ASSET_PACK_FLAGS, ASSET_PACK_FORMAT_VERSION, ASSET_PACK_MAGIC, AssetHandle, AssetPack,
    AssetPackError, AssetServer, AssetSource, MAX_ASSET_KIND_LEN, MAX_ASSET_PATH_LEN,
};

fn sample_pack() -> AssetPack {
    AssetPack::from_entries([
        AssetSource::new("textures/hero.png", vec![0x89, b'P', b'N', b'G']).with_kind("texture"),
        AssetSource::new("audio/theme.wav", vec![1, 2, 3, 4, 5]).with_kind("audio"),
        AssetSource::new("texts/readme.txt", b"hello".to_vec()),
    ])
    .unwrap()
}

fn sign_body(mut body: Vec<u8>) -> Vec<u8> {
    let digest = blake3::hash(&body);
    body.extend_from_slice(digest.as_bytes());
    body
}

fn pack_header(blob_count: u32, entry_count: u32) -> Vec<u8> {
    let mut body = Vec::new();
    body.extend_from_slice(&ASSET_PACK_MAGIC);
    body.extend_from_slice(&ASSET_PACK_FORMAT_VERSION.to_le_bytes());
    body.extend_from_slice(&ASSET_PACK_FLAGS.to_le_bytes());
    body.extend_from_slice(&blob_count.to_le_bytes());
    body.extend_from_slice(&entry_count.to_le_bytes());
    body
}

#[test]
fn asset_pack_encode_decode_round_trip_is_canonical() {
    let pack = sample_pack();
    assert_eq!(pack.len(), 3);
    assert!(!pack.is_empty());
    assert_eq!(pack.get("texts/readme.txt"), Some(&b"hello"[..]));
    assert_eq!(
        pack.entry("textures/hero.png").unwrap().kind.as_deref(),
        Some("texture")
    );
    assert_eq!(pack.entry("texts/readme.txt").unwrap().kind, None);

    let paths: Vec<&str> = pack.entries().map(|e| e.path.as_str()).collect();
    assert_eq!(
        paths,
        vec!["audio/theme.wav", "texts/readme.txt", "textures/hero.png"]
    );

    let encoded = pack.encode();
    assert_eq!(&encoded[..4], b"APKG");
    assert_eq!(&encoded[4..6], &ASSET_PACK_FORMAT_VERSION.to_le_bytes());
    assert_eq!(&encoded[6..8], &ASSET_PACK_FLAGS.to_le_bytes());

    let decoded = AssetPack::decode(&encoded).unwrap();
    assert_eq!(decoded, pack);
    assert_eq!(decoded.pack_hash(), pack.pack_hash());
    assert_eq!(decoded.encode(), encoded);
    assert_eq!(decoded.get("audio/theme.wav"), Some(&[1, 2, 3, 4, 5][..]));
    assert_eq!(decoded.entries().count(), 3);
}

#[test]
fn asset_pack_encoding_is_independent_of_insertion_order() {
    let forward = AssetPack::from_entries([
        AssetSource::new("a.txt", b"alpha".to_vec()).with_kind("text"),
        AssetSource::new("dir/b.bin", vec![0, 1, 2, 3]),
        AssetSource::new("z/deep/c.dat", b"gamma".to_vec()).with_kind("data"),
    ])
    .unwrap();
    let reversed = AssetPack::from_entries([
        AssetSource::new("z/deep/c.dat", b"gamma".to_vec()).with_kind("data"),
        AssetSource::new("dir/b.bin", vec![0, 1, 2, 3]),
        AssetSource::new("a.txt", b"alpha".to_vec()).with_kind("text"),
    ])
    .unwrap();
    let mut incremental = AssetPack::new();
    incremental
        .insert("dir/b.bin", None, &[0, 1, 2, 3])
        .unwrap();
    incremental.insert("a.txt", Some("text"), b"alpha").unwrap();
    incremental
        .insert("z/deep/c.dat", Some("data"), b"gamma")
        .unwrap();

    assert_eq!(forward.encode(), reversed.encode());
    assert_eq!(forward.encode(), incremental.encode());
    assert_eq!(forward.pack_hash(), reversed.pack_hash());
    assert_eq!(forward.pack_hash(), incremental.pack_hash());
}

#[test]
fn asset_pack_deduplicates_content_blobs_and_prunes_unused() {
    let mut pack = AssetPack::from_entries([
        AssetSource::new("a.txt", b"shared".to_vec()),
        AssetSource::new("dir/b.txt", b"shared".to_vec()),
        AssetSource::new("c.txt", b"other".to_vec()),
        AssetSource::new("empty.dat", Vec::new()),
    ])
    .unwrap();
    assert_eq!(pack.len(), 4);
    assert_eq!(pack.blob_count(), 3);
    assert_eq!(pack.total_entry_bytes(), 6 + 6 + 5);
    assert_eq!(pack.total_blob_bytes(), 6 + 5);
    let shared_hash = pack.entry("a.txt").unwrap().hash;
    assert_eq!(pack.entry("dir/b.txt").unwrap().hash, shared_hash);
    assert_eq!(pack.blob(shared_hash), Some(&b"shared"[..]));
    assert_eq!(pack.get("empty.dat"), Some(&[][..]));

    let removed = pack.remove("a.txt").unwrap();
    assert_eq!(removed.path, "a.txt");
    assert_eq!(pack.blob_count(), 3);
    let removed = pack.remove("dir/b.txt").unwrap();
    assert_eq!(removed.hash, shared_hash);
    assert_eq!(pack.blob_count(), 2);
    assert_eq!(pack.blob(shared_hash), None);
    assert_eq!(pack.total_blob_bytes(), 5);
    assert_eq!(pack.get("a.txt"), None);

    let encoded = pack.encode();
    let decoded = AssetPack::decode(&encoded).unwrap();
    assert_eq!(decoded, pack);
}

#[test]
fn asset_pack_decode_rejects_corruption_and_truncation() {
    let encoded = sample_pack().encode();

    let mut bad_magic = encoded.clone();
    bad_magic[0] = b'X';
    assert_eq!(
        AssetPack::decode(&bad_magic).unwrap_err(),
        AssetPackError::InvalidMagic
    );

    let mut bad_version = encoded.clone();
    bad_version[4..6].copy_from_slice(&99u16.to_le_bytes());
    assert_eq!(
        AssetPack::decode(&bad_version).unwrap_err(),
        AssetPackError::UnsupportedVersion(99)
    );

    let mut bad_flags = encoded.clone();
    bad_flags[6..8].copy_from_slice(&1u16.to_le_bytes());
    assert_eq!(
        AssetPack::decode(&bad_flags).unwrap_err(),
        AssetPackError::UnsupportedFlags(1)
    );

    let mut flipped = encoded.clone();
    let midpoint = encoded.len() / 2;
    flipped[midpoint] ^= 0x55;
    assert!(matches!(
        AssetPack::decode(&flipped).unwrap_err(),
        AssetPackError::ChecksumMismatch { .. }
    ));

    let mut bad_footer = encoded.clone();
    *bad_footer.last_mut().unwrap() ^= 0xff;
    assert!(matches!(
        AssetPack::decode(&bad_footer).unwrap_err(),
        AssetPackError::ChecksumMismatch { .. }
    ));

    assert!(matches!(
        AssetPack::decode(&encoded[..10]).unwrap_err(),
        AssetPackError::Truncated { .. }
    ));
    assert!(AssetPack::decode(&encoded[..encoded.len() - 1]).is_err());

    let mut appended = encoded;
    appended.push(0xaa);
    assert!(matches!(
        AssetPack::decode(&appended).unwrap_err(),
        AssetPackError::ChecksumMismatch { .. }
    ));
}

#[test]
fn asset_pack_decode_rejects_bad_blob_hash_unsorted_entries_and_unused_blobs() {
    // Declared blob hash does not match blob bytes (checksum is valid).
    let data = b"abc";
    let mut body = pack_header(1, 0);
    body.extend_from_slice(&[0_u8; 32]);
    body.extend_from_slice(&(data.len() as u32).to_le_bytes());
    body.extend_from_slice(data);
    let signed = sign_body(body);
    assert!(matches!(
        AssetPack::decode(&signed).unwrap_err(),
        AssetPackError::BlobHashMismatch { .. }
    ));

    // Manifest entries are not strictly sorted by path.
    let data = b"x";
    let hash = blake3::hash(data);
    let mut body = pack_header(1, 2);
    body.extend_from_slice(hash.as_bytes());
    body.extend_from_slice(&(data.len() as u32).to_le_bytes());
    body.extend_from_slice(data);
    for path in ["b.txt", "a.txt"] {
        body.extend_from_slice(&(path.len() as u16).to_le_bytes());
        body.extend_from_slice(path.as_bytes());
        body.extend_from_slice(&0u16.to_le_bytes());
        body.extend_from_slice(hash.as_bytes());
        body.extend_from_slice(&(data.len() as u32).to_le_bytes());
    }
    let signed = sign_body(body);
    assert_eq!(
        AssetPack::decode(&signed).unwrap_err(),
        AssetPackError::UnsortedEntries("a.txt".to_string())
    );

    // A valid blob that no manifest entry references is non-canonical.
    let mut body = pack_header(1, 0);
    body.extend_from_slice(hash.as_bytes());
    body.extend_from_slice(&(data.len() as u32).to_le_bytes());
    body.extend_from_slice(data);
    let signed = sign_body(body);
    assert!(matches!(
        AssetPack::decode(&signed).unwrap_err(),
        AssetPackError::UnusedBlob(_)
    ));
}

#[test]
fn asset_pack_rejects_path_traversal_and_invalid_kinds() {
    let invalid_paths = [
        "",
        "/absolute.txt",
        "../escape.txt",
        "dir/../../escape.txt",
        "dir/./file.txt",
        "./file.txt",
        "dir//file.txt",
        "dir/",
        "dir\\file.txt",
        "bad\u{0007}name.txt",
    ];
    for path in invalid_paths {
        let mut pack = AssetPack::new();
        let err = pack.insert(path, None, b"x").unwrap_err();
        assert!(
            matches!(err, AssetPackError::InvalidPath { .. }),
            "path {path:?} should fail with InvalidPath, got {err:?}"
        );
        assert!(pack.is_empty());
    }

    let too_long = "a".repeat(MAX_ASSET_PATH_LEN + 1);
    assert!(matches!(
        AssetPack::new().insert(&too_long, None, b"x").unwrap_err(),
        AssetPackError::InvalidPath { .. }
    ));

    for kind in ["", "bad\nkind"] {
        assert!(matches!(
            AssetPack::new()
                .insert("ok.txt", Some(kind), b"x")
                .unwrap_err(),
            AssetPackError::InvalidKind { .. }
        ));
    }
    let too_long_kind = "k".repeat(MAX_ASSET_KIND_LEN + 1);
    assert!(matches!(
        AssetPack::new()
            .insert("ok.txt", Some(&too_long_kind), b"x")
            .unwrap_err(),
        AssetPackError::InvalidKind { .. }
    ));

    let mut pack = AssetPack::new();
    pack.insert("nested/dir/ok.txt", Some("text"), b"ok")
        .unwrap();
    assert_eq!(pack.get("nested/dir/ok.txt"), Some(&b"ok"[..]));
}

#[test]
fn asset_server_resolves_handles_and_reports_stats() {
    let pack = sample_pack();
    let pack_hash = pack.pack_hash();
    let server = AssetServer::with_pack(pack);

    let handle = server.handle_for_path("textures/hero.png").unwrap();
    assert_eq!(handle.generation(), 1);
    assert_eq!(
        handle.content_hash(),
        server.pack().entry("textures/hero.png").unwrap().hash
    );
    assert_eq!(
        handle.path_hash(),
        AssetHandle::path_digest("textures/hero.png")
    );
    assert!(server.is_valid(handle));
    assert_eq!(
        server.read_bytes(handle),
        Some(&[0x89, b'P', b'N', b'G'][..])
    );
    assert_eq!(
        server.read_path("audio/theme.wav"),
        Some(&[1, 2, 3, 4, 5][..])
    );
    assert_eq!(server.path_of(handle), Some("textures/hero.png"));
    assert_eq!(server.generation("textures/hero.png"), Some(1));

    let resolved = server.resolve(handle).unwrap();
    assert_eq!(resolved.path, "textures/hero.png");
    assert_eq!(resolved.kind, Some("texture"));
    assert_eq!(resolved.content_hash, handle.content_hash());
    assert_eq!(resolved.generation, 1);
    assert_eq!(resolved.bytes, &[0x89, b'P', b'N', b'G'][..]);

    let serialized = serde_json::to_string(&handle).unwrap();
    let round_tripped: AssetHandle = serde_json::from_str(&serialized).unwrap();
    assert_eq!(round_tripped, handle);

    assert_eq!(server.handle_for_path("missing.png"), None);
    assert_eq!(server.read_path("missing.png"), None);
    assert_eq!(server.generation("missing.png"), None);
    let forged = AssetHandle::for_path("missing.png", handle.content_hash(), 1);
    assert!(!server.is_valid(forged));
    assert!(server.resolve(forged).is_none());
    assert_eq!(server.path_of(forged), None);

    let stats = server.stats();
    assert_eq!(stats.entry_count, 3);
    assert_eq!(stats.blob_count, 3);
    assert_eq!(stats.total_entry_bytes, 4 + 5 + 5);
    assert_eq!(stats.total_blob_bytes, 4 + 5 + 5);
    assert_eq!(stats.revision, 1);
    assert_eq!(stats.load_count, 1);
    assert_eq!(stats.reload_count, 0);
    assert_eq!(stats.invalidation_count, 0);
    assert_eq!(server.pack().pack_hash(), pack_hash);
}

#[test]
fn asset_server_reload_entry_invalidates_only_on_content_change() {
    let pack = AssetPack::from_entries([
        AssetSource::new("keep.txt", b"keep".to_vec()),
        AssetSource::new("change.txt", b"v1".to_vec()).with_kind("text"),
    ])
    .unwrap();
    let mut server = AssetServer::with_pack(pack);

    let keep_handle = server.handle_for_path("keep.txt").unwrap();
    let old_handle = server.handle_for_path("change.txt").unwrap();
    assert_eq!(old_handle.generation(), 1);

    let new_handle = server.reload_entry("change.txt", b"v2").unwrap();
    assert_ne!(new_handle.content_hash(), old_handle.content_hash());
    assert_eq!(new_handle.generation(), 2);
    assert!(!server.is_valid(old_handle));
    assert!(server.resolve(old_handle).is_none());
    assert!(server.read_bytes(old_handle).is_none());
    assert_eq!(server.path_of(old_handle), Some("change.txt"));
    assert!(server.is_valid(new_handle));
    assert_eq!(server.read_bytes(new_handle), Some(&b"v2"[..]));
    assert_eq!(
        server.resolve(new_handle).unwrap().kind,
        Some("text"),
        "reload_entry preserves entry kind metadata"
    );
    assert!(server.is_valid(keep_handle));
    assert_eq!(server.read_bytes(keep_handle), Some(&b"keep"[..]));

    let stats = server.stats();
    assert_eq!(stats.revision, 2);
    assert_eq!(stats.reload_count, 1);
    assert_eq!(stats.invalidation_count, 1);

    // Identical reload keeps the current generation and handle valid.
    let identical_handle = server.reload_entry("change.txt", b"v2").unwrap();
    assert_eq!(identical_handle, new_handle);
    assert!(server.is_valid(new_handle));
    assert_eq!(server.read_bytes(new_handle), Some(&b"v2"[..]));
    let stats = server.stats();
    assert_eq!(stats.revision, 3);
    assert_eq!(stats.reload_count, 2);
    assert_eq!(stats.invalidation_count, 1);

    // Multiple content changes bump the generation each time.
    let third_handle = server.reload_entry("change.txt", b"v3").unwrap();
    assert_eq!(third_handle.generation(), 3);
    assert!(!server.is_valid(new_handle));
    assert!(!server.is_valid(old_handle));
    assert!(server.is_valid(third_handle));
    let fourth_handle = server.reload_entry("change.txt", b"v4").unwrap();
    assert_eq!(fourth_handle.generation(), 4);
    assert!(!server.is_valid(third_handle));
    assert!(server.is_valid(fourth_handle));
    assert!(server.is_valid(keep_handle));

    let stats = server.stats();
    assert_eq!(stats.revision, 5);
    assert_eq!(stats.reload_count, 4);
    assert_eq!(stats.invalidation_count, 3);
    assert_eq!(stats.entry_count, 2);
    assert_eq!(stats.blob_count, 2);

    let err = server.reload_entry("missing.txt", b"x").unwrap_err();
    assert_eq!(err, AssetPackError::MissingEntry("missing.txt".to_string()));
    assert_eq!(server.stats().revision, 5);
    assert_eq!(server.stats().reload_count, 4);

    // Reloaded pack remains canonical and round-trips through `.apkg`.
    let encoded = server.pack().encode();
    let decoded = AssetPack::decode(&encoded).unwrap();
    assert_eq!(decoded, *server.pack());
}

#[test]
fn asset_server_hot_reload_pack_reports_diff_and_invalidates_stale_handles() {
    let initial = AssetPack::from_entries([
        AssetSource::new("a.txt", b"alpha".to_vec()),
        AssetSource::new("b.txt", b"beta".to_vec()),
        AssetSource::new("c.txt", b"gamma".to_vec()),
    ])
    .unwrap();
    let mut server = AssetServer::with_pack(initial);

    let a_handle = server.handle_for_path("a.txt").unwrap();
    let b_handle = server.handle_for_path("b.txt").unwrap();
    let c_handle = server.handle_for_path("c.txt").unwrap();
    let initial_hash = server.pack().pack_hash();

    // Identical pack reload keeps all handles valid and bumps no generations.
    let identical_report = server.reload_pack(server.pack().clone());
    assert!(identical_report.added.is_empty());
    assert!(identical_report.removed.is_empty());
    assert!(identical_report.changed.is_empty());
    assert_eq!(identical_report.unchanged_count, 3);
    assert_eq!(identical_report.invalidated, 0);
    assert_eq!(identical_report.pack_hash, initial_hash);
    assert_eq!(identical_report.revision, 2);
    assert!(server.is_valid(a_handle));
    assert!(server.is_valid(b_handle));
    assert!(server.is_valid(c_handle));
    assert_eq!(server.stats().invalidation_count, 0);
    assert_eq!(server.stats().reload_count, 1);

    // Hot reload changes b, removes c, adds d, keeps a unchanged.
    let reloaded = AssetPack::from_entries([
        AssetSource::new("a.txt", b"alpha".to_vec()),
        AssetSource::new("b.txt", b"beta-v2".to_vec()),
        AssetSource::new("d.txt", b"delta".to_vec()),
    ])
    .unwrap();
    let reloaded_hash = reloaded.pack_hash();
    let report = server.apply_hot_reload(reloaded);
    assert_eq!(report.added, vec!["d.txt".to_string()]);
    assert_eq!(report.removed, vec!["c.txt".to_string()]);
    assert_eq!(report.changed, vec!["b.txt".to_string()]);
    assert_eq!(report.unchanged_count, 1);
    assert_eq!(report.invalidated, 2);
    assert_eq!(report.pack_hash, reloaded_hash);
    assert_eq!(report.revision, 3);

    assert!(server.is_valid(a_handle));
    assert_eq!(server.generation("a.txt"), Some(1));
    assert!(!server.is_valid(b_handle));
    assert!(!server.is_valid(c_handle));
    let new_b = server.handle_for_path("b.txt").unwrap();
    assert_eq!(new_b.generation(), 2);
    assert_ne!(new_b.content_hash(), b_handle.content_hash());
    assert!(server.is_valid(new_b));
    assert_eq!(server.read_bytes(new_b), Some(&b"beta-v2"[..]));
    let d_handle = server.handle_for_path("d.txt").unwrap();
    assert_eq!(d_handle.generation(), 1);
    assert!(server.is_valid(d_handle));
    assert_eq!(server.read_path("c.txt"), None);
    assert_eq!(server.path_of(c_handle), None);

    let stats = server.stats();
    assert_eq!(stats.entry_count, 3);
    assert_eq!(stats.blob_count, 3);
    assert_eq!(stats.revision, 3);
    assert_eq!(stats.load_count, 1);
    assert_eq!(stats.reload_count, 2);
    assert_eq!(stats.invalidation_count, 2);

    // A second reload changing b again bumps the generation further.
    let third = AssetPack::from_entries([
        AssetSource::new("a.txt", b"alpha".to_vec()),
        AssetSource::new("b.txt", b"beta-v3".to_vec()),
        AssetSource::new("d.txt", b"delta".to_vec()),
    ])
    .unwrap();
    let report = server.apply_hot_reload(third);
    assert_eq!(report.changed, vec!["b.txt".to_string()]);
    assert_eq!(report.unchanged_count, 2);
    assert_eq!(report.invalidated, 1);
    assert_eq!(report.revision, 4);
    assert!(!server.is_valid(new_b));
    let third_b = server.handle_for_path("b.txt").unwrap();
    assert_eq!(third_b.generation(), 3);
    assert!(server.is_valid(third_b));
    assert!(server.is_valid(a_handle));
    assert!(server.is_valid(d_handle));
    assert_eq!(server.stats().invalidation_count, 3);
    assert_eq!(server.stats().reload_count, 3);
}

#[test]
fn asset_server_load_pack_can_replace_existing_state() {
    let mut server = AssetServer::new();
    assert_eq!(server.stats().revision, 0);
    assert_eq!(server.stats().load_count, 0);

    let first = AssetPack::from_entries([AssetSource::new("a.txt", b"one".to_vec())]).unwrap();
    let report = server.load_pack(first);
    assert_eq!(report.added, vec!["a.txt".to_string()]);
    assert_eq!(report.revision, 1);
    let old_handle = server.handle_for_path("a.txt").unwrap();

    let second = AssetPack::from_entries([
        AssetSource::new("a.txt", b"two".to_vec()),
        AssetSource::new("b.txt", b"three".to_vec()),
    ])
    .unwrap();
    let report = server.load_pack(second);
    assert_eq!(report.added, vec!["b.txt".to_string()]);
    assert_eq!(report.changed, vec!["a.txt".to_string()]);
    assert_eq!(report.invalidated, 1);
    assert_eq!(report.revision, 2);
    assert!(!server.is_valid(old_handle));
    assert_eq!(server.read_path("a.txt"), Some(&b"two"[..]));
    assert_eq!(server.read_path("b.txt"), Some(&b"three"[..]));

    let stats = server.stats();
    assert_eq!(stats.load_count, 2);
    assert_eq!(stats.reload_count, 0);
    assert_eq!(stats.invalidation_count, 1);
    assert_eq!(stats.entry_count, 2);
}

#[test]
fn from_entries_matches_repeated_insert_bit_for_bit() {
    let sources = vec![
        AssetSource::new("a.txt", b"shared".to_vec()).with_kind("text"),
        AssetSource::new("dir/b.bin", b"shared".to_vec()).with_kind("data"),
        AssetSource::new("keep.txt", b"shared".to_vec()),
        AssetSource::new("a.txt", b"override-unique".to_vec()).with_kind("text2"),
        AssetSource::new("c.txt", b"transient".to_vec()),
        AssetSource::new("c.txt", b"final".to_vec()).with_kind("final-kind"),
        AssetSource::new("empty.dat", Vec::new()),
        AssetSource::new("dir/b.bin", b"final".to_vec()).with_kind("binary"),
    ];
    let batched = AssetPack::from_entries(sources.clone()).unwrap();
    let mut repeated = AssetPack::new();
    for source in &sources {
        repeated
            .insert(&source.path, source.kind.as_deref(), &source.bytes)
            .unwrap();
    }

    assert_eq!(batched.len(), repeated.len());
    assert_eq!(batched.blob_count(), repeated.blob_count());
    assert_eq!(batched.total_entry_bytes(), repeated.total_entry_bytes());
    assert_eq!(batched.total_blob_bytes(), repeated.total_blob_bytes());
    assert_eq!(
        batched.entries().collect::<Vec<_>>(),
        repeated.entries().collect::<Vec<_>>()
    );
    assert_eq!(batched.encode(), repeated.encode());
    assert_eq!(batched.pack_hash(), repeated.pack_hash());
    assert_eq!(batched, repeated);

    assert_eq!(batched.len(), 5);
    assert_eq!(batched.blob_count(), 4);
    let transient_hash = StateHash::from(blake3::hash(b"transient"));
    assert_eq!(batched.blob(transient_hash), None);
    assert_eq!(repeated.blob(transient_hash), None);
    assert_eq!(batched.get("a.txt"), Some(&b"override-unique"[..]));
    assert_eq!(
        batched.entry("a.txt").unwrap().kind.as_deref(),
        Some("text2")
    );
    assert_eq!(batched.get("keep.txt"), Some(&b"shared"[..]));
    assert_eq!(batched.get("c.txt"), batched.get("dir/b.bin"));

    let decoded = AssetPack::decode(&batched.encode()).unwrap();
    assert_eq!(decoded, batched);
    assert_eq!(decoded.pack_hash(), batched.pack_hash());
}

#[test]
fn from_entries_error_cases_match_repeated_insert() {
    let invalid_path_sources = vec![
        AssetSource::new("ok.txt", b"ok".to_vec()),
        AssetSource::new("../escape.txt", b"bad".to_vec()),
    ];
    let batch_err = AssetPack::from_entries(invalid_path_sources.clone()).unwrap_err();
    let mut repeated = AssetPack::new();
    repeated.insert("ok.txt", None, b"ok").unwrap();
    let insert_err = repeated.insert("../escape.txt", None, b"bad").unwrap_err();
    assert_eq!(batch_err, insert_err);
    assert!(matches!(batch_err, AssetPackError::InvalidPath { .. }));

    let invalid_kind_sources = vec![
        AssetSource::new("ok.txt", b"ok".to_vec()).with_kind("text"),
        AssetSource::new("other.txt", b"bad".to_vec()).with_kind("bad\nkind"),
    ];
    let batch_err = AssetPack::from_entries(invalid_kind_sources).unwrap_err();
    let mut repeated = AssetPack::new();
    repeated.insert("ok.txt", Some("text"), b"ok").unwrap();
    let insert_err = repeated
        .insert("other.txt", Some("bad\nkind"), b"bad")
        .unwrap_err();
    assert_eq!(batch_err, insert_err);
    assert!(matches!(batch_err, AssetPackError::InvalidKind { .. }));

    // Duplicate path: last writer wins and the old payload is pruned.
    let pack = AssetPack::from_entries([
        AssetSource::new("dup.txt", b"one".to_vec()),
        AssetSource::new("dup.txt", b"two".to_vec()).with_kind("k"),
    ])
    .unwrap();
    assert_eq!(pack.len(), 1);
    assert_eq!(pack.blob_count(), 1);
    assert_eq!(pack.get("dup.txt"), Some(&b"two"[..]));
    assert_eq!(pack.entry("dup.txt").unwrap().kind.as_deref(), Some("k"));
    let old_hash = StateHash::from(blake3::hash(b"one"));
    assert_eq!(pack.blob(old_hash), None);
}

#[test]
fn from_entries_handles_large_pack_and_is_order_independent() {
    let sources: Vec<AssetSource> = (0..500)
        .map(|i| {
            AssetSource::new(
                format!("textures/terrain/tile_{i:04}.bin"),
                format!("payload-{i}").into_bytes(),
            )
            .with_kind(if i % 2 == 0 { "texture" } else { "data" })
        })
        .collect();
    let forward = AssetPack::from_entries(sources.clone()).unwrap();
    let reversed = AssetPack::from_entries(sources.into_iter().rev()).unwrap();
    assert_eq!(forward.len(), 500);
    assert_eq!(forward.blob_count(), 500);
    assert_eq!(forward.encode(), reversed.encode());
    assert_eq!(forward.pack_hash(), reversed.pack_hash());

    let encoded = forward.encode();
    let decoded = AssetPack::decode(&encoded).unwrap();
    assert_eq!(decoded, forward);
    assert_eq!(decoded.encode(), encoded);
}

#[test]
fn asset_server_reload_entry_identical_reload_preserves_pack_bytes_and_handles() {
    let pack = AssetPack::from_entries([
        AssetSource::new("a.txt", b"alpha".to_vec()).with_kind("text"),
        AssetSource::new("b.txt", b"beta".to_vec()),
    ])
    .unwrap();
    let mut server = AssetServer::with_pack(pack);
    let handle = server.handle_for_path("a.txt").unwrap();
    let before_hash = server.pack().pack_hash();
    let before_bytes = server.pack().encode();
    let before_stats = server.stats();

    // Identical reload keeps pack bytes, hash, generation, and handle unchanged.
    let same = server.reload_entry("a.txt", b"alpha").unwrap();
    assert_eq!(same, handle);
    assert_eq!(server.pack().pack_hash(), before_hash);
    assert_eq!(server.pack().encode(), before_bytes);
    assert_eq!(server.generation("a.txt"), Some(1));
    assert!(server.is_valid(handle));
    let stats = server.stats();
    assert_eq!(stats.revision, before_stats.revision + 1);
    assert_eq!(stats.reload_count, before_stats.reload_count + 1);
    assert_eq!(stats.invalidation_count, before_stats.invalidation_count);
    assert_eq!(stats.entry_count, before_stats.entry_count);
    assert_eq!(stats.blob_count, before_stats.blob_count);

    // Missing path errors without touching state or counters.
    let err = server.reload_entry("missing.txt", b"x").unwrap_err();
    assert_eq!(err, AssetPackError::MissingEntry("missing.txt".to_string()));
    assert_eq!(server.stats(), stats);
    assert_eq!(server.pack().encode(), before_bytes);

    // Changed reload replaces content, bumps generation, and prunes the old blob.
    let new_handle = server.reload_entry("a.txt", b"beta").unwrap();
    assert_eq!(new_handle.generation(), 2);
    assert_ne!(new_handle.content_hash(), handle.content_hash());
    assert!(!server.is_valid(handle));
    assert!(server.is_valid(new_handle));
    assert_eq!(server.read_path("a.txt"), Some(&b"beta"[..]));
    assert_eq!(server.resolve(new_handle).unwrap().kind, Some("text"));
    assert_eq!(
        server.pack().entry("a.txt").unwrap().hash,
        server.pack().entry("b.txt").unwrap().hash
    );
    assert_eq!(server.stats().blob_count, 1);
    assert_eq!(
        server.pack().blob(StateHash::from(blake3::hash(b"alpha"))),
        None
    );
    assert_ne!(server.pack().pack_hash(), before_hash);
    let encoded = server.pack().encode();
    assert_eq!(AssetPack::decode(&encoded).unwrap(), *server.pack());

    let stats = server.stats();
    assert_eq!(stats.revision, before_stats.revision + 2);
    assert_eq!(stats.reload_count, before_stats.reload_count + 2);
    assert_eq!(
        stats.invalidation_count,
        before_stats.invalidation_count + 1
    );
    assert_eq!(stats.total_blob_bytes, 4);
}
