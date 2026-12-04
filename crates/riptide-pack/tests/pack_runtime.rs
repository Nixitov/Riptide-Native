use riptide_pack::{PackLookupError, PackReader, PipelineKey, Stage};

#[test]
fn thousand_entry_reader_hashes_each_blob_once() {
    let mut builder = riptide_pack::PackBuilder::default();
    let mut keys = Vec::new();
    for index in 0..1_000_u32 {
        let source = index.to_le_bytes();
        let blob = vec![index as u8; 16];
        keys.push(
            builder
                .add(Stage::Cs, &source, b"", blob)
                .expect("add thousand-entry input"),
        );
    }
    let (bytes, _) = builder.build().expect("build thousand-entry pack");
    let mut reader = PackReader::open(bytes).expect("open thousand-entry pack");
    for _ in 0..10 {
        for key in &keys {
            reader.lookup(key).expect("lookup every entry");
        }
    }
    assert_eq!(reader.blob_hashes(), 1_000);
    assert_eq!(reader.coverage().get(Stage::Cs).hits, 10_000);
    println!(
        "lookups=10000 blob_hashes={} entries={}",
        reader.blob_hashes(),
        reader.entries().count()
    );
}

#[test]
fn reader_hashes_a_mismatched_blob_once() {
    const DIRECTORY_START: usize = 44;
    const ENTRY_LEN: usize = 81;
    const BLOB_HASH_OFFSET: usize = 49;

    let mut builder = riptide_pack::PackBuilder::default();
    let bad = builder
        .add(Stage::Cs, b"bad", b"", b"first blob".to_vec())
        .unwrap();
    let good_blob = b"valid blob";
    let good = builder
        .add(Stage::Cs, b"good", b"", good_blob.to_vec())
        .unwrap();
    let (mut bytes, manifest) = builder.build().unwrap();
    let index = manifest
        .pipelines
        .iter()
        .position(|entry| entry.key == bad)
        .unwrap();
    bytes[DIRECTORY_START + index * ENTRY_LEN + BLOB_HASH_OFFSET] ^= 1;
    let directory_end = DIRECTORY_START + manifest.pipelines.len() * ENTRY_LEN;
    let root = blake3::hash(&bytes[DIRECTORY_START..directory_end]);
    bytes[12..DIRECTORY_START].copy_from_slice(root.as_bytes());

    let mut reader = PackReader::open(bytes).unwrap();
    assert_eq!(reader.blob_hashes(), 0);
    for _ in 0..2 {
        assert_eq!(
            reader.lookup(&bad),
            Err(PackLookupError::BlobHashMismatch { entry: index })
        );
    }
    assert_eq!(reader.blob_hashes(), 1);
    assert_eq!(reader.lookup(&good), Ok(good_blob.as_slice()));
    assert_eq!(reader.blob_hashes(), 2);
    assert_eq!(reader.coverage().get(Stage::Cs).hits, 1);
    assert_eq!(reader.coverage().get(Stage::Cs).misses, 0);
}

#[test]
fn an_empty_reader_answers_a_named_miss() {
    let (bytes, _) = riptide_pack::PackBuilder::default().build().unwrap();
    let mut reader = PackReader::open(bytes).unwrap();
    let key = PipelineKey::derive(Stage::Cs, b"absent", b"");
    assert_eq!(
        reader.lookup(&key),
        Err(riptide_pack::PackLookupError::Miss(
            riptide_pack::PackMiss {
                key: key.hash,
                stage: Stage::Cs,
            }
        ))
    );
    assert_eq!(reader.coverage().get(Stage::Cs).misses, 1);
}
