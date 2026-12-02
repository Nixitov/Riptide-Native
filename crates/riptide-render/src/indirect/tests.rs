use super::{ArgumentKind, IndirectError, IndirectRecord, Signature, Summary, decode, summarize};

fn draw_signature(stride: u32) -> Signature {
    Signature {
        kind: ArgumentKind::Draw,
        stride,
    }
}

fn bytes(words: &[u32]) -> Vec<u8> {
    words.iter().flat_map(|word| word.to_le_bytes()).collect()
}

#[test]
fn decodes_draws_from_a_nonzero_offset_with_stride_padding() {
    let args = bytes(&[99, 0x0102_0304, 2, 3, 4, 99, 5, 6, 7, 8, 99]);
    assert_eq!(
        decode(draw_signature(20), &args, 4, 2, None, None).unwrap(),
        [
            IndirectRecord::Draw {
                vertex_count_per_instance: 0x0102_0304,
                instance_count: 2,
                start_vertex_location: 3,
                start_instance_location: 4,
            },
            IndirectRecord::Draw {
                vertex_count_per_instance: 5,
                instance_count: 6,
                start_vertex_location: 7,
                start_instance_location: 8,
            },
        ]
    );
}

#[test]
fn decodes_indexed_draw_with_signed_base_vertex() {
    let sig = Signature {
        kind: ArgumentKind::try_from(1).unwrap(),
        stride: 20,
    };
    assert_eq!(
        decode(
            sig,
            &bytes(&[15, 16, 17, 0xffff_ffec, 18]),
            0,
            1,
            None,
            None
        )
        .unwrap(),
        [IndirectRecord::DrawIndexed {
            index_count_per_instance: 15,
            instance_count: 16,
            start_index_location: 17,
            base_vertex_location: -20,
            start_instance_location: 18,
        }]
    );
}

#[test]
fn decodes_compute_console_and_mesh_dispatches() {
    let args = bytes(&[3, 8, 13]);
    let dispatch = IndirectRecord::Dispatch {
        thread_group_count_x: 3,
        thread_group_count_y: 8,
        thread_group_count_z: 13,
    };
    for kind in [2, 105] {
        let sig = Signature {
            kind: ArgumentKind::try_from(kind).unwrap(),
            stride: 12,
        };
        assert_eq!(sig.kind, ArgumentKind::Dispatch);
        assert_eq!(decode(sig, &args, 0, 1, None, None).unwrap(), [dispatch]);
    }
    let mesh = Signature {
        kind: ArgumentKind::try_from(10).unwrap(),
        stride: 12,
    };
    assert_eq!(
        decode(mesh, &args, 0, 1, None, None).unwrap(),
        [IndirectRecord::DispatchMesh {
            thread_group_count_x: 3,
            thread_group_count_y: 8,
            thread_group_count_z: 13,
        }]
    );
}

#[test]
fn decodes_only_the_effective_record_count() {
    let one_record = [0; 16];
    let two_records = [0; 32];
    let sig = draw_signature(16);
    assert_eq!(
        decode(sig, &two_records, 0, 2, None, None).unwrap().len(),
        2
    );
    assert_eq!(
        decode(sig, &one_record, 0, 9, Some(1), Some(4))
            .unwrap()
            .len(),
        1
    );
    assert_eq!(
        decode(sig, &one_record, 0, 1, Some(9), Some(4))
            .unwrap()
            .len(),
        1
    );
    assert!(decode(sig, &[], 0, 9, Some(0), Some(4)).unwrap().is_empty());
    assert!(decode(sig, &[], 0, 0, None, None).unwrap().is_empty());
}

#[test]
fn rejects_unsupported_argument_kinds() {
    assert_eq!(ArgumentKind::try_from(0), Ok(ArgumentKind::Draw));
    for kind in [3, 4, 5, 6, 7, 8, 9, 11, u32::MAX] {
        assert_eq!(
            ArgumentKind::try_from(kind),
            Err(IndirectError::UnsupportedKind(kind))
        );
    }
}

#[test]
fn rejects_strides_below_each_kind_minimum() {
    for (kind, minimum) in [
        (ArgumentKind::Draw, 16),
        (ArgumentKind::DrawIndexed, 20),
        (ArgumentKind::Dispatch, 12),
        (ArgumentKind::DispatchMesh, 12),
    ] {
        let stride = minimum - 4;
        let sig = Signature { kind, stride };
        let error = IndirectError::StrideTooSmall { stride, minimum };
        assert_eq!(sig.validate(), Err(error));
        assert_eq!(decode(sig, &[], 0, 1, None, None), Err(error));
    }
}

#[test]
fn rejects_unaligned_stride_and_offsets() {
    let cases = [
        (draw_signature(17), 0, None, "stride"),
        (draw_signature(16), 2, None, "argument offset"),
        (draw_signature(16), 0, Some(6), "count offset"),
    ];
    for (sig, offset, count_offset, what) in cases {
        assert_eq!(
            decode(sig, &[0; 32], offset, 1, Some(1), count_offset),
            Err(IndirectError::Misaligned { what })
        );
    }
}

#[test]
fn rejects_truncation_including_the_final_stride_padding() {
    assert_eq!(
        decode(draw_signature(16), &[0; 35], 4, 2, None, None),
        Err(IndirectError::Truncated {
            needed: 36,
            have: 35,
        })
    );
    assert_eq!(
        decode(draw_signature(20), &[0; 16], 0, 1, None, None),
        Err(IndirectError::Truncated {
            needed: 20,
            have: 16,
        })
    );
}

#[test]
fn rejects_record_span_and_end_offset_overflow() {
    let sig = draw_signature(16);
    assert_eq!(
        decode(sig, &[], 0, u32::MAX, None, None),
        Err(IndirectError::Overflow)
    );
    assert_eq!(
        decode(sig, &[], u64::MAX - 3, 1, None, None),
        Err(IndirectError::Overflow)
    );
}

#[test]
fn summarizes_draws_and_each_dispatch_class() {
    let records: Vec<_> = [0, 1, 2, 10, 105]
        .into_iter()
        .flat_map(|kind| {
            let sig = Signature {
                kind: ArgumentKind::try_from(kind).unwrap(),
                stride: 20,
            };
            decode(sig, &[0; 20], 0, 1, None, None).unwrap()
        })
        .collect();
    assert_eq!(
        summarize(&records),
        Summary {
            draws: 2,
            dispatches: 2,
            mesh_dispatches: 1,
        }
    );
    assert_eq!(summarize(&[]), Summary::default());
}

#[test]
fn deterministic_random_buffers_do_not_panic() {
    let mut state = 0x82;
    let mut next = || {
        state = u32::wrapping_add(u32::wrapping_mul(state, 1_664_525), 1_013_904_223);
        state
    };
    let kinds = [0, 1, 2, 10, 105, 3, 9, u32::MAX];
    let mut args = [0; 256];
    let mut decoded_nonempty = false;
    for _ in 0..4096 {
        let raw_kind = kinds[(next() >> 24) as usize % kinds.len()];
        let Ok(kind) = ArgumentKind::try_from(raw_kind) else {
            continue;
        };
        let sig = Signature {
            kind,
            stride: (next() >> 24) % 9 * 4 + (next() >> 30 == 0) as u32,
        };
        let offset = u64::from((next() >> 24) % 12) * 4 + u64::from(next() >> 30 == 0);
        let max_count = (next() >> 24) % 12;
        let count = (next() >> 31 == 0).then(|| (next() >> 24) % 12);
        let count_offset = count.map(|_| u64::from((next() >> 24) % 4));
        let len = (next() >> 24) as usize;
        for byte in &mut args[..len] {
            *byte = (next() >> 24) as u8;
        }
        if let Ok(records) = decode(sig, &args[..len], offset, max_count, count, count_offset) {
            assert_eq!(
                records.len(),
                count.unwrap_or(max_count).min(max_count) as usize
            );
            decoded_nonempty |= !records.is_empty();
        }
    }
    assert!(decoded_nonempty);
}
