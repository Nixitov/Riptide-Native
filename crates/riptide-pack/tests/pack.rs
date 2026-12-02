use riptide_pack::{Pack, PackBuilder, PackError, PackMiss, PipelineKey, Stage, StageCoverage};

fn add(builder: &mut PackBuilder, stage: Stage, source: &[u8], blob: &[u8]) -> PipelineKey {
    builder
        .add(stage, source, b"mode=default", blob.to_vec())
        .expect("add pipeline")
}

#[test]
fn round_trip_resolves_the_manifest_key() {
    let blob = b"DXIL\x00\xfe\x19";
    let mut builder = PackBuilder::default();
    let key = builder
        .add(Stage::Cs, b"compute source", b"wave=64", blob.to_vec())
        .expect("a pack accepts its first pipeline");
    let (bytes, manifest) = builder.build().expect("build the pack");
    assert_eq!(manifest.pipelines.len(), 1);
    assert_eq!(manifest.pipelines[0].key, key);
    assert_eq!(
        manifest.pipelines[0].blob_hash,
        *blake3::hash(blob).as_bytes()
    );

    let mut pack = Pack::parse(&bytes).expect("load the built pack");
    assert_eq!(pack.root_hash(), manifest.root_hash);
    assert_eq!(pack.resolve(key).expect("the key resolves"), blob);
}

#[test]
fn key_hash_has_versioned_and_length_prefixed_fields() {
    let key = PipelineKey::derive(Stage::Cs, b"ab", b"c");
    let canonical = b"riptide-pack-key\x01\0\0\0\
        \x01\0\0\0\0\0\0\0\x02\x02\0\0\0\0\0\0\0ab\x01\0\0\0\0\0\0\0c";
    assert_eq!(key.hash, *blake3::hash(canonical).as_bytes());
    for (stage, source, flags) in [
        (Stage::Cs, b"a".as_slice(), b"bc".as_slice()),
        (Stage::Cs, b"c".as_slice(), b"ab".as_slice()),
        (Stage::Gs, b"ab".as_slice(), b"c".as_slice()),
    ] {
        assert_ne!(key.hash, PipelineKey::derive(stage, source, flags).hash);
    }
}

#[test]
fn pack_bytes_and_manifest_do_not_depend_on_input_order() {
    let inputs = [
        (Stage::Vs, b"vertex".as_slice(), b"DXIL1".as_slice()),
        (Stage::Ps, b"pixel".as_slice(), b"DXIL2".as_slice()),
        (Stage::Cs, b"compute".as_slice(), b"DXIL3".as_slice()),
    ];
    let build = |order: [usize; 3]| {
        let mut builder = PackBuilder::default();
        for index in order {
            let (stage, source, blob) = inputs[index];
            add(&mut builder, stage, source, blob);
        }
        builder.build().expect("build a three-entry pack")
    };
    let (bytes, manifest) = build([0, 1, 2]);
    let (permuted_bytes, permuted_manifest) = build([2, 0, 1]);
    assert_eq!(manifest.root_hash, permuted_manifest.root_hash);
    assert_eq!(manifest, permuted_manifest);
    assert_eq!(bytes, permuted_bytes);
}

#[test]
fn the_root_depends_on_blob_content_even_at_the_same_length() {
    let build = |blob: &[u8]| {
        let mut builder = PackBuilder::default();
        add(&mut builder, Stage::Vs, b"same source", blob);
        builder.build().expect("build a one-entry pack").1
    };
    let first = build(b"DXIL1");
    let second = build(b"DXIL2");
    assert_eq!(first.pipelines[0].key, second.pipelines[0].key);
    assert_ne!(first.root_hash, second.root_hash);
}

#[test]
fn duplicate_inputs_are_rejected_without_replacing_the_first_blob() {
    let mut builder = PackBuilder::default();
    let key = add(&mut builder, Stage::Vs, b"same source", b"DXIL1");
    assert_eq!(
        builder.add(
            Stage::Vs,
            b"same source",
            b"mode=default",
            b"DXIL2".to_vec()
        ),
        Err(PackError::DuplicateKey)
    );
    let (bytes, _) = builder.build().expect("build after refusing the duplicate");
    let mut pack = Pack::parse(&bytes).expect("parse the pack");
    assert_eq!(
        pack.resolve(key).expect("the original key resolves"),
        b"DXIL1"
    );
}

#[test]
fn accepts_an_empty_pack_and_empty_blobs() {
    let (empty, manifest) = PackBuilder::default().build().unwrap();
    let pack = Pack::parse(&empty).unwrap();
    assert!(manifest.pipelines.is_empty());
    assert_eq!(pack.root_hash(), *blake3::hash(b"").as_bytes());

    let mut builder = PackBuilder::default();
    let empty_blob = add(&mut builder, Stage::Ms, b"mesh", b"");
    add(&mut builder, Stage::Ps, b"pixel", b"DXIL");
    let (bytes, _) = builder.build().unwrap();
    let mut pack = Pack::parse(&bytes).unwrap();
    assert_eq!(pack.resolve(empty_blob), Ok(b"".as_slice()));
}

#[test]
fn coverage_counts_resolves_and_named_misses_by_stage() {
    let mut builder = PackBuilder::default();
    let vs = add(&mut builder, Stage::Vs, b"vertex", b"DXIL1");
    let ps = add(&mut builder, Stage::Ps, b"pixel", b"DXIL2");
    let as_miss = PipelineKey::derive(Stage::As, b"absent", b"");
    let ps_miss = PipelineKey::derive(Stage::Ps, b"absent", b"");
    let wrong_stage = PipelineKey {
        stage: Stage::Gs,
        ..vs
    };
    let (bytes, manifest) = builder.build().expect("build a two-stage pack");
    let mut pack = Pack::parse(&bytes).expect("parse the pack");
    assert_eq!(pack.coverage(), &manifest.coverage);
    for key in [vs, vs, ps] {
        assert!(pack.resolve(key).is_ok());
    }
    for key in [as_miss, ps_miss, as_miss, wrong_stage] {
        let miss = pack.resolve(key).expect_err("no fallback");
        assert_eq!(
            miss,
            PackMiss {
                key: key.hash,
                stage: key.stage
            }
        );
        assert!(
            miss.to_string()
                .contains(blake3::Hash::from_bytes(key.hash).to_hex().as_str())
        );
    }
    for stage in Stage::ALL {
        let (entries, hits, misses) = match stage {
            Stage::Vs => (1, 2, 0),
            Stage::Ps => (1, 1, 1),
            Stage::As => (0, 0, 2),
            Stage::Gs => (0, 0, 1),
            _ => (0, 0, 0),
        };
        assert_eq!(
            *pack.coverage().get(stage),
            StageCoverage {
                entries,
                hits,
                misses
            }
        );
        assert_eq!(
            *manifest.coverage.get(stage),
            StageCoverage {
                entries,
                hits: 0,
                misses: 0
            }
        );
    }
}
