use aetheria_script::{
    KV_CANONICAL_MAGIC, MAX_KV_ENTRIES, MAX_KV_KEY_BYTES, MAX_KV_TOTAL_BYTES, MAX_KV_VALUE_BYTES,
    ScriptKvError, ScriptKvStore,
};

#[test]
fn crud_and_byte_tracking() {
    let mut store = ScriptKvStore::new();
    assert!(store.is_empty());
    assert_eq!(store.len(), 0);
    assert_eq!(store.total_bytes(), 0);
    assert_eq!(store.script_kv_get("missing"), None);
    assert_eq!(store.script_kv_remove("missing"), None);

    assert_eq!(store.script_kv_set("beta", vec![1, 2, 3]).unwrap(), None);
    assert_eq!(store.script_kv_set("alpha", vec![9]).unwrap(), None);
    assert_eq!(store.len(), 2);
    assert!(!store.is_empty());
    // "beta"(4)+3 + "alpha"(5)+1 = 13
    assert_eq!(store.total_bytes(), 13);
    assert_eq!(store.script_kv_get("beta"), Some(&[1, 2, 3][..]));
    assert_eq!(store.script_kv_get("alpha"), Some(&[9][..]));

    // Keys iterate in canonical sorted order.
    let keys: Vec<&str> = store.keys().collect();
    assert_eq!(keys, vec!["alpha", "beta"]);

    // Overwrite returns previous value and updates total_bytes accurately.
    let prev = store.script_kv_set("beta", vec![4, 5]).unwrap();
    assert_eq!(prev, Some(vec![1, 2, 3]));
    assert_eq!(store.total_bytes(), 12);
    assert_eq!(store.len(), 2);

    // Remove frees key + value bytes.
    let removed = store.script_kv_remove("alpha");
    assert_eq!(removed, Some(vec![9]));
    assert_eq!(store.total_bytes(), 6);
    assert_eq!(store.len(), 1);

    store.clear();
    assert!(store.is_empty());
    assert_eq!(store.total_bytes(), 0);
}

#[test]
fn enforces_key_and_value_caps_atomically() {
    let mut store = ScriptKvStore::new();
    assert_eq!(
        store.script_kv_set("", vec![1]),
        Err(ScriptKvError::EmptyKey)
    );

    let max_key = "k".repeat(MAX_KV_KEY_BYTES);
    assert_eq!(store.script_kv_set(&max_key, vec![1]), Ok(None));

    let too_long_key = "k".repeat(MAX_KV_KEY_BYTES + 1);
    assert_eq!(
        store.script_kv_set(&too_long_key, vec![1]),
        Err(ScriptKvError::KeyTooLong {
            key_bytes: MAX_KV_KEY_BYTES + 1,
            max_bytes: MAX_KV_KEY_BYTES,
        })
    );

    let max_val = vec![0xAB; MAX_KV_VALUE_BYTES];
    assert_eq!(store.script_kv_set("v", max_val), Ok(None));

    let too_large_val = vec![0xCD; MAX_KV_VALUE_BYTES + 1];
    assert_eq!(
        store.script_kv_set("v", too_large_val),
        Err(ScriptKvError::ValueTooLarge {
            value_bytes: MAX_KV_VALUE_BYTES + 1,
            max_bytes: MAX_KV_VALUE_BYTES,
        })
    );

    // Original value untouched after failed overwrite.
    assert_eq!(
        store.script_kv_get("v").map(<[u8]>::len),
        Some(MAX_KV_VALUE_BYTES)
    );
}

#[test]
fn enforces_entry_cap_and_allows_overwrite_at_cap() {
    let mut store = ScriptKvStore::new();
    for i in 0..MAX_KV_ENTRIES {
        let key = format!("k{i:03}");
        assert_eq!(store.script_kv_set(&key, vec![i as u8]), Ok(None));
    }
    assert_eq!(store.len(), MAX_KV_ENTRIES);

    // New key rejected at cap.
    assert_eq!(
        store.script_kv_set("overflow", vec![0]),
        Err(ScriptKvError::EntryCapExceeded {
            max_entries: MAX_KV_ENTRIES,
        })
    );

    // Overwriting existing key succeeds at cap.
    let prev = store.script_kv_set("k000", vec![42]).unwrap();
    assert_eq!(prev, Some(vec![0]));
    assert_eq!(store.len(), MAX_KV_ENTRIES);
}

#[test]
fn enforces_total_bytes_cap_atomically() {
    let mut store = ScriptKvStore::new();
    let mut idx = 0usize;
    loop {
        let key = format!("b{idx:03}");
        let remaining = MAX_KV_TOTAL_BYTES.saturating_sub(store.total_bytes());
        if remaining <= key.len() {
            break;
        }
        let val_len = (remaining - key.len()).min(MAX_KV_VALUE_BYTES);
        store.script_kv_set(&key, vec![idx as u8; val_len]).unwrap();
        idx += 1;
        if store.total_bytes() == MAX_KV_TOTAL_BYTES {
            break;
        }
    }
    assert_eq!(store.total_bytes(), MAX_KV_TOTAL_BYTES);
    let hash_before = store.state_hash();

    let err = store.script_kv_set("extra", vec![1]).unwrap_err();
    assert_eq!(
        err,
        ScriptKvError::TotalBytesCapExceeded {
            next_total_bytes: MAX_KV_TOTAL_BYTES + 6,
            max_total_bytes: MAX_KV_TOTAL_BYTES,
        }
    );
    assert_eq!(store.total_bytes(), MAX_KV_TOTAL_BYTES);
    assert_eq!(store.state_hash(), hash_before);
}

#[test]
fn state_hash_is_insertion_order_independent_and_matches_canonical_bytes() {
    let mut a = ScriptKvStore::new();
    a.script_kv_set("z", vec![3, 4]).unwrap();
    a.script_kv_set("a", vec![1]).unwrap();
    a.script_kv_set("m", vec![2]).unwrap();

    let mut b = ScriptKvStore::new();
    b.script_kv_set("a", vec![1]).unwrap();
    b.script_kv_set("m", vec![2]).unwrap();
    b.script_kv_set("z", vec![3, 4]).unwrap();

    assert_eq!(a.canonical_bytes(), b.canonical_bytes());
    assert_eq!(a.state_hash(), b.state_hash());
    assert_eq!(&a.canonical_bytes()[..4], &KV_CANONICAL_MAGIC);
    assert_eq!(
        a.state_hash(),
        *blake3::hash(&a.canonical_bytes()).as_bytes()
    );

    // Exact cross-target test vector verified identically in scriptBridgeKvStore.test.ts.
    let mut vec_store = ScriptKvStore::new();
    vec_store.script_kv_set("score", vec![0x00, 0x2A]).unwrap();
    vec_store.script_kv_set("flag", vec![1]).unwrap();
    let expected_bytes: Vec<u8> = vec![
        b'A', b'K', b'V', b'1', // magic
        2, 0, 0, 0, // entry count = 2
        4, 0, 0, 0, b'f', b'l', b'a', b'g', 1, 0, 0, 0, 1, // "flag" -> [1]
        5, 0, 0, 0, b's', b'c', b'o', b'r', b'e', 2, 0, 0, 0, 0x00,
        0x2A, // "score" -> [0, 42]
    ];
    assert_eq!(vec_store.canonical_bytes(), expected_bytes);
}

#[test]
fn serde_round_trip_and_invalid_deserialize_rejection() {
    let mut store = ScriptKvStore::new();
    store.script_kv_set("hp", vec![100]).unwrap();
    store.script_kv_set("name", b"aria".to_vec()).unwrap();

    let json = serde_json::to_string(&store).unwrap();
    let decoded: ScriptKvStore = serde_json::from_str(&json).unwrap();
    assert_eq!(decoded, store);
    assert_eq!(decoded.total_bytes(), store.total_bytes());
    assert_eq!(decoded.state_hash(), store.state_hash());

    // Deserializing oversized value must fail validation.
    let huge = vec![1u8; MAX_KV_VALUE_BYTES + 1];
    let bad_json = serde_json::json!({ "entries": { "bad": huge } }).to_string();
    assert!(serde_json::from_str::<ScriptKvStore>(&bad_json).is_err());

    // Deserializing empty key must fail validation.
    let empty_key_json = serde_json::json!({ "entries": { "": [1, 2] } }).to_string();
    assert!(serde_json::from_str::<ScriptKvStore>(&empty_key_json).is_err());
}
