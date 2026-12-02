use riptide_pack::{
    TranslationCache,
    cache::{CacheCounters, CacheMiss, CachePutError, source_hash},
};

#[test]
fn hits_the_same_source_twice_and_names_a_changed_source_miss() {
    let mut cache = TranslationCache::default();
    let source = b"source 1";
    let hash = source_hash(source);
    let translated = b"DXIL\x01";
    cache.put(hash, translated.to_vec()).unwrap();

    assert_eq!(cache.get(&hash), Some(translated.as_slice()));
    assert_eq!(
        cache.lookup(&source_hash(b"source 1")),
        Ok(translated.as_slice())
    );

    let changed = source_hash(b"source 2");
    let miss = cache.lookup(&changed).unwrap_err();
    assert_eq!(
        miss,
        CacheMiss {
            source_hash: changed
        }
    );
    assert!(
        miss.to_string()
            .contains(blake3::Hash::from_bytes(changed).to_hex().as_str())
    );
    assert_eq!(cache.counters().hits, 2);
    assert_eq!(cache.counters().misses, 1);
}

#[test]
fn identical_puts_succeed_and_conflicts_leave_the_first_blob_in_place() {
    let mut cache = TranslationCache::default();
    let hash = source_hash(b"source");
    let translated = b"DXIL\x01";
    cache.put(hash, translated.to_vec()).unwrap();
    cache.put(hash, translated.to_vec()).unwrap();

    let error = cache.put(hash, b"DXIL\x02".to_vec()).unwrap_err();
    assert_eq!(error, CachePutError::Conflict { source_hash: hash });
    assert!(
        error
            .to_string()
            .contains(blake3::Hash::from_bytes(hash).to_hex().as_str())
    );
    assert_eq!(cache.get(&hash), Some(translated.as_slice()));
}

#[test]
fn an_empty_translation_is_rejected_and_leaves_no_entry() {
    let mut cache = TranslationCache::default();
    let hash = source_hash(b"source");

    assert_eq!(cache.put(hash, Vec::new()), Err(CachePutError::EmptyBlob));
    assert_eq!(cache.get(&hash), None);
    assert_eq!(cache.counters().hits, 0);
    assert_eq!(cache.counters().misses, 1);
}

#[test]
fn counters_distinguish_put_input_from_newly_stored_bytes() {
    let mut cache = TranslationCache::default();
    let first = source_hash(b"source 1");
    let second = source_hash(b"source 2");

    cache.put(first, b"DXIL".to_vec()).unwrap();
    cache.put(second, b"DXIL2".to_vec()).unwrap();
    cache.put(first, b"DXIL".to_vec()).unwrap();
    assert!(cache.put(first, b"DXIL!!".to_vec()).is_err());
    assert!(cache.put(second, Vec::new()).is_err());

    assert_eq!(
        *cache.counters(),
        CacheCounters {
            hits: 0,
            misses: 0,
            puts: 5,
            bytes_translated: 19,
            bytes_stored: 9,
        }
    );
}
