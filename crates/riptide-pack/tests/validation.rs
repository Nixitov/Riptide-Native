use riptide_pack::{Pack, PackBuilder, PackError, Stage};

// Offsets from the public version 1 layout.
const HEADER_LEN: usize = 44;
const ENTRY_LEN: usize = 81;
const PAYLOAD_START: usize = HEADER_LEN + 2 * ENTRY_LEN;

fn pack_bytes() -> Vec<u8> {
    let mut builder = PackBuilder::default();
    for (stage, blob) in [(Stage::Hs, b"DXIL\x01"), (Stage::Ds, b"DXIL\x02")] {
        builder.add(stage, blob, &[], blob.to_vec()).unwrap();
    }
    builder.build().unwrap().0
}

#[test]
fn rejects_bad_header_and_truncated_directory() {
    let valid = pack_bytes();
    for length in [0, HEADER_LEN - 1, HEADER_LEN, PAYLOAD_START - 1] {
        assert_eq!(
            Pack::parse(&valid[..length]).unwrap_err(),
            PackError::Truncated
        );
    }
    let mut bytes = valid.clone();
    bytes[0] = b'Z';
    assert_eq!(Pack::parse(&bytes).unwrap_err(), PackError::BadMagic);
    let mut bytes = valid.clone();
    bytes[4..8].copy_from_slice(&2u32.to_le_bytes());
    assert_eq!(
        Pack::parse(&bytes).unwrap_err(),
        PackError::UnsupportedVersion(2)
    );
    let mut bytes = valid;
    bytes[8..12].copy_from_slice(&u32::MAX.to_le_bytes());
    assert_eq!(Pack::parse(&bytes).unwrap_err(), PackError::Truncated);
}

#[test]
fn rejects_duplicate_unsorted_or_invalid_stage_entries() {
    let valid = pack_bytes();
    let mut bytes = valid.clone();
    bytes.copy_within(HEADER_LEN..HEADER_LEN + 32, HEADER_LEN + ENTRY_LEN);
    assert_eq!(Pack::parse(&bytes).unwrap_err(), PackError::DuplicateKey);

    let first_key = &valid[HEADER_LEN..HEADER_LEN + 32];
    let second_key_start = HEADER_LEN + ENTRY_LEN;
    let mut bytes = valid.clone();
    bytes.copy_within(second_key_start..second_key_start + 32, HEADER_LEN);
    bytes[second_key_start..second_key_start + 32].copy_from_slice(first_key);
    assert_eq!(Pack::parse(&bytes).unwrap_err(), PackError::UnsortedKeys);

    let mut bytes = valid;
    bytes[HEADER_LEN + 32] = 8;
    assert_eq!(Pack::parse(&bytes).unwrap_err(), PackError::InvalidStage(8));
}

fn set_blob_offset(bytes: &mut [u8], index: usize, offset: u64) {
    let field = HEADER_LEN + index * ENTRY_LEN + 33;
    bytes[field..field + 8].copy_from_slice(&offset.to_le_bytes());
}

#[test]
fn rejects_out_of_range_or_overlapping_blobs() {
    let valid = pack_bytes();
    assert_eq!(
        Pack::parse(&valid[..valid.len() - 1]).unwrap_err(),
        PackError::BlobOutOfRange(1)
    );
    for offset in [0, valid.len() as u64, u64::MAX] {
        let mut bytes = valid.clone();
        set_blob_offset(&mut bytes, 0, offset);
        assert_eq!(
            Pack::parse(&bytes).unwrap_err(),
            PackError::BlobOutOfRange(0)
        );
    }
    let mut bytes = valid;
    set_blob_offset(&mut bytes, 1, PAYLOAD_START as u64 + 4);
    assert_eq!(
        Pack::parse(&bytes).unwrap_err(),
        PackError::OverlappingBlobs(1)
    );
}

#[test]
fn rejects_gaps_and_trailing_bytes() {
    let mut bytes = pack_bytes();
    bytes.push(0);
    assert_eq!(
        Pack::parse(&bytes).unwrap_err(),
        PackError::NonContiguousBlobs
    );
    set_blob_offset(&mut bytes, 1, PAYLOAD_START as u64 + 6);
    assert_eq!(
        Pack::parse(&bytes).unwrap_err(),
        PackError::NonContiguousBlobs
    );
}

#[test]
fn rejects_corrupt_root_and_payload_hashes() {
    let valid = pack_bytes();
    assert_eq!(
        &valid[12..HEADER_LEN],
        blake3::hash(&valid[HEADER_LEN..PAYLOAD_START]).as_bytes()
    );
    let mut bytes = valid.clone();
    bytes[12] ^= 1;
    assert_eq!(
        Pack::parse(&bytes).unwrap_err(),
        PackError::RootHashMismatch
    );
    let mut bytes = valid;
    bytes[PAYLOAD_START] ^= 1;
    assert_eq!(
        Pack::parse(&bytes).unwrap_err(),
        PackError::BlobHashMismatch(0)
    );
}
