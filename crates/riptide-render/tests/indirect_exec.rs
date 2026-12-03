use std::convert::Infallible;

use riptide_render::indirect::{ArgumentKind, IndirectError, Signature};
use riptide_render::indirect_exec::{
    Buffer, ExecuteError, HostList, IndirectCall, execute_indirect, execute_indirect_with_contents,
};

#[derive(Debug, PartialEq, Eq)]
struct Captured {
    signature: Signature,
    max_count: u32,
    count: Option<u32>,
    argument_offset: u64,
    arguments: Vec<u8>,
    count_offset: Option<u64>,
    count_buffer: Option<Vec<u8>>,
}

#[derive(Default)]
struct FakeList {
    calls: Vec<Captured>,
}

impl HostList for FakeList {
    type Error = Infallible;

    fn execute_indirect(&mut self, call: &IndirectCall<'_>) -> Result<(), Self::Error> {
        self.calls.push(Captured {
            signature: call.signature,
            max_count: call.max_count,
            count: call.count,
            argument_offset: call.arguments.offset,
            arguments: call.arguments.bytes.to_vec(),
            count_offset: call.count_buffer.map(|buffer| buffer.offset),
            count_buffer: call.count_buffer.map(|buffer| buffer.bytes.to_vec()),
        });
        Ok(())
    }
}

fn signature(kind: ArgumentKind, stride: u32) -> Signature {
    Signature { kind, stride }
}

#[test]
fn draw_uses_max_count_when_there_is_no_count_buffer() {
    let args = vec![0x11; 32];
    let mut host = FakeList::default();
    execute_indirect(
        &mut host,
        signature(ArgumentKind::Draw, 16),
        2,
        Buffer {
            bytes: &args,
            offset: 0,
        },
        None,
    )
    .unwrap();

    assert_eq!(
        host.calls,
        [Captured {
            signature: signature(ArgumentKind::Draw, 16),
            max_count: 2,
            count: None,
            argument_offset: 0,
            arguments: args,
            count_offset: None,
            count_buffer: None,
        }]
    );
}

#[test]
fn draw_indexed_reads_the_count_buffer() {
    let args = vec![0x22; 60];
    let mut count_bytes = vec![0u8; 8];
    count_bytes[4..8].copy_from_slice(&2u32.to_le_bytes());
    let mut host = FakeList::default();
    execute_indirect(
        &mut host,
        signature(ArgumentKind::DrawIndexed, 20),
        3,
        Buffer {
            bytes: &args,
            offset: 0,
        },
        Some(Buffer {
            bytes: &count_bytes,
            offset: 4,
        }),
    )
    .unwrap();

    assert_eq!(
        host.calls,
        [Captured {
            signature: signature(ArgumentKind::DrawIndexed, 20),
            max_count: 3,
            count: Some(2),
            argument_offset: 0,
            arguments: args,
            count_offset: Some(4),
            count_buffer: Some(count_bytes),
        }]
    );
}

#[test]
fn dispatch_and_mesh_keep_their_signature() {
    for kind in [ArgumentKind::Dispatch, ArgumentKind::DispatchMesh] {
        let args = vec![0x33; 12];
        let mut host = FakeList::default();
        execute_indirect(
            &mut host,
            signature(kind, 12),
            1,
            Buffer {
                bytes: &args,
                offset: 0,
            },
            None,
        )
        .unwrap();
        assert_eq!(host.calls[0].signature, signature(kind, 12));
        assert_eq!(host.calls[0].count, None);
    }
}

#[test]
fn zero_count_is_a_valid_host_call() {
    let args = vec![0u8; 16];
    let count_bytes = 0u32.to_le_bytes();
    let mut host = FakeList::default();
    execute_indirect(
        &mut host,
        signature(ArgumentKind::Draw, 16),
        4,
        Buffer {
            bytes: &args,
            offset: 0,
        },
        Some(Buffer {
            bytes: &count_bytes,
            offset: 0,
        }),
    )
    .unwrap();
    assert_eq!(host.calls[0].count, Some(0));
    assert_eq!(host.calls.len(), 1);
}

#[test]
fn validation_errors_make_no_host_call() {
    let sig = signature(ArgumentKind::Draw, 16);
    let args = vec![0u8; 16];

    let mut host = FakeList::default();
    let err = execute_indirect(
        &mut host,
        sig,
        0,
        Buffer {
            bytes: &args,
            offset: 0,
        },
        None,
    )
    .unwrap_err();
    assert!(matches!(err, ExecuteError::MaxCountZero));

    let short_count = [0u8; 3];
    let err = execute_indirect(
        &mut host,
        sig,
        1,
        Buffer {
            bytes: &args,
            offset: 0,
        },
        Some(Buffer {
            bytes: &short_count,
            offset: 0,
        }),
    )
    .unwrap_err();
    assert!(matches!(
        err,
        ExecuteError::CountTruncated { offset: 0, have: 3 }
    ));

    let count_bytes = 5u32.to_le_bytes();
    let err = execute_indirect(
        &mut host,
        sig,
        2,
        Buffer {
            bytes: &args,
            offset: 0,
        },
        Some(Buffer {
            bytes: &count_bytes,
            offset: 2,
        }),
    )
    .unwrap_err();
    assert!(matches!(err, ExecuteError::CountMisaligned { offset: 2 }));

    let err = execute_indirect(
        &mut host,
        sig,
        1,
        Buffer {
            bytes: &args,
            offset: 2,
        },
        None,
    )
    .unwrap_err();
    assert!(matches!(
        err,
        ExecuteError::Indirect(IndirectError::Misaligned { .. })
    ));

    let err = execute_indirect(
        &mut host,
        sig,
        1,
        Buffer {
            bytes: &args,
            offset: 20,
        },
        None,
    )
    .unwrap_err();
    assert!(matches!(
        err,
        ExecuteError::ArgumentOffsetPastEnd {
            offset: 20,
            have: 16
        }
    ));

    let short_args = vec![0u8; 8];
    let err = execute_indirect(
        &mut host,
        sig,
        1,
        Buffer {
            bytes: &short_args,
            offset: 0,
        },
        None,
    )
    .unwrap_err();
    assert!(matches!(
        err,
        ExecuteError::Indirect(IndirectError::Truncated { .. })
    ));

    let err = execute_indirect(
        &mut host,
        signature(ArgumentKind::Draw, 8),
        1,
        Buffer {
            bytes: &args,
            offset: 0,
        },
        None,
    )
    .unwrap_err();
    assert!(matches!(
        err,
        ExecuteError::Indirect(IndirectError::StrideTooSmall { .. })
    ));

    assert!(host.calls.is_empty());
}

#[test]
fn normal_path_clamps_count_above_max() {
    let args = vec![0u8; 32];
    let count_bytes = 5u32.to_le_bytes();
    let mut host = FakeList::default();
    execute_indirect(
        &mut host,
        signature(ArgumentKind::Draw, 16),
        2,
        Buffer {
            bytes: &args,
            offset: 0,
        },
        Some(Buffer {
            bytes: &count_bytes,
            offset: 0,
        }),
    )
    .unwrap();

    assert_eq!(host.calls.len(), 1);
    assert_eq!(host.calls[0].count, Some(2));
}

#[test]
fn strict_contents_return_the_decoded_records() {
    let count_bytes = 1u32.to_le_bytes();
    let mut host = FakeList::default();

    let mut draw = vec![0u8; 16];
    for (index, value) in [1u32, 2, 3, 4].into_iter().enumerate() {
        draw[index * 4..index * 4 + 4].copy_from_slice(&value.to_le_bytes());
    }
    let call = IndirectCall {
        signature: signature(ArgumentKind::Draw, 16),
        max_count: 1,
        arguments: Buffer {
            bytes: &draw,
            offset: 0,
        },
        count: None,
        count_buffer: Some(Buffer {
            bytes: &count_bytes,
            offset: 0,
        }),
    };
    let records = execute_indirect_with_contents(&mut host, call, &draw, Some(1)).unwrap();
    assert_eq!(
        records,
        [riptide_render::indirect::IndirectRecord::Draw {
            vertex_count_per_instance: 1,
            instance_count: 2,
            start_vertex_location: 3,
            start_instance_location: 4,
        }]
    );

    let mut indexed = vec![0u8; 20];
    for (index, value) in [5u32, 6, 7].into_iter().enumerate() {
        indexed[index * 4..index * 4 + 4].copy_from_slice(&value.to_le_bytes());
    }
    indexed[12..16].copy_from_slice(&(-2i32).to_le_bytes());
    indexed[16..20].copy_from_slice(&8u32.to_le_bytes());
    let call = IndirectCall {
        signature: signature(ArgumentKind::DrawIndexed, 20),
        max_count: 1,
        arguments: Buffer {
            bytes: &indexed,
            offset: 0,
        },
        count: None,
        count_buffer: Some(Buffer {
            bytes: &count_bytes,
            offset: 0,
        }),
    };
    let records = execute_indirect_with_contents(&mut host, call, &indexed, Some(1)).unwrap();
    assert_eq!(
        records,
        [riptide_render::indirect::IndirectRecord::DrawIndexed {
            index_count_per_instance: 5,
            instance_count: 6,
            start_index_location: 7,
            base_vertex_location: -2,
            start_instance_location: 8,
        }]
    );

    for kind in [ArgumentKind::Dispatch, ArgumentKind::DispatchMesh] {
        let mut bytes = vec![0u8; 12];
        for (index, value) in [9u32, 10, 11].into_iter().enumerate() {
            bytes[index * 4..index * 4 + 4].copy_from_slice(&value.to_le_bytes());
        }
        let call = IndirectCall {
            signature: signature(kind, 12),
            max_count: 1,
            arguments: Buffer {
                bytes: &bytes,
                offset: 0,
            },
            count: None,
            count_buffer: Some(Buffer {
                bytes: &count_bytes,
                offset: 0,
            }),
        };
        let records = execute_indirect_with_contents(&mut host, call, &bytes, Some(1)).unwrap();
        assert_eq!(records.len(), 1);
        match records[0] {
            riptide_render::indirect::IndirectRecord::Dispatch {
                thread_group_count_x: 9,
                thread_group_count_y: 10,
                thread_group_count_z: 11,
            }
            | riptide_render::indirect::IndirectRecord::DispatchMesh {
                thread_group_count_x: 9,
                thread_group_count_y: 10,
                thread_group_count_z: 11,
            } => {}
            other => panic!("unexpected record: {other:?}"),
        }
    }
}

#[test]
fn strict_contents_reject_count_above_max_without_a_host_call() {
    let args = vec![0u8; 16];
    let count_bytes = 5u32.to_le_bytes();
    let call = IndirectCall {
        signature: signature(ArgumentKind::Draw, 16),
        max_count: 2,
        arguments: Buffer {
            bytes: &args,
            offset: 0,
        },
        count: None,
        count_buffer: Some(Buffer {
            bytes: &count_bytes,
            offset: 0,
        }),
    };
    let mut host = FakeList::default();
    let err = execute_indirect_with_contents(&mut host, call, &args, Some(5)).unwrap_err();
    assert!(matches!(
        err,
        ExecuteError::CountAboveMax { count: 5, max: 2 }
    ));
    assert!(host.calls.is_empty());
}

#[test]
fn strict_contents_reject_a_cpu_count_that_disagrees_with_the_buffer() {
    let args = vec![0u8; 16];
    let count_bytes = 2u32.to_le_bytes();
    let call = IndirectCall {
        signature: signature(ArgumentKind::Draw, 16),
        max_count: 4,
        arguments: Buffer {
            bytes: &args,
            offset: 0,
        },
        count: None,
        count_buffer: Some(Buffer {
            bytes: &count_bytes,
            offset: 0,
        }),
    };
    let mut host = FakeList::default();
    let err = execute_indirect_with_contents(&mut host, call, &args, Some(3)).unwrap_err();
    assert!(matches!(
        err,
        ExecuteError::CountValueMismatch {
            buffer: 2,
            contents: 3
        }
    ));
    assert!(host.calls.is_empty());
}

#[test]
fn strict_without_a_count_buffer_uses_max_count() {
    let args = vec![0x44; 32];
    let call = IndirectCall {
        signature: signature(ArgumentKind::Draw, 16),
        max_count: 2,
        arguments: Buffer {
            bytes: &args,
            offset: 0,
        },
        count: None,
        count_buffer: None,
    };
    let mut host = FakeList::default();
    let records = execute_indirect_with_contents(&mut host, call, &args, None).unwrap();
    assert_eq!(records.len(), 2);
    assert_eq!(host.calls.len(), 1);
    assert_eq!(host.calls[0].count, None);
}

#[test]
fn strict_rejects_a_cpu_count_without_a_count_buffer() {
    let args = vec![0x55; 32];
    let call = IndirectCall {
        signature: signature(ArgumentKind::Draw, 16),
        max_count: 2,
        arguments: Buffer {
            bytes: &args,
            offset: 0,
        },
        count: None,
        count_buffer: None,
    };
    let mut host = FakeList::default();
    let err = execute_indirect_with_contents(&mut host, call, &args, Some(1)).unwrap_err();
    assert!(matches!(
        err,
        ExecuteError::CountValueWithoutBuffer { contents: 1 }
    ));
    assert!(host.calls.is_empty());
}

#[test]
fn strict_rejects_a_host_argument_span_shorter_than_validated_contents() {
    let contents = vec![0x66; 32];
    let host_arguments = vec![0x77; 16];
    let call = IndirectCall {
        signature: signature(ArgumentKind::Draw, 16),
        max_count: 2,
        arguments: Buffer {
            bytes: &host_arguments,
            offset: 0,
        },
        count: None,
        count_buffer: None,
    };
    let mut host = FakeList::default();

    let err = execute_indirect_with_contents(&mut host, call, &contents, None).unwrap_err();

    assert!(matches!(
        err,
        ExecuteError::Indirect(IndirectError::Truncated {
            needed: 32,
            have: 16
        })
    ));
    assert!(host.calls.is_empty());
}

#[test]
fn strict_zero_count_does_not_require_host_argument_bytes() {
    let empty: [u8; 0] = [];
    let count_bytes = 0u32.to_le_bytes();
    let call = IndirectCall {
        signature: signature(ArgumentKind::Draw, 16),
        max_count: 2,
        arguments: Buffer {
            bytes: &empty,
            offset: 0,
        },
        count: None,
        count_buffer: Some(Buffer {
            bytes: &count_bytes,
            offset: 0,
        }),
    };
    let mut host = FakeList::default();

    let records = execute_indirect_with_contents(&mut host, call, &empty, Some(0)).unwrap();

    assert!(records.is_empty());
    assert_eq!(host.calls.len(), 1);
    assert_eq!(host.calls[0].count, Some(0));
}

#[test]
fn random_small_inputs_do_not_panic() {
    let mut state = 0x1234_5678_9abc_def0u64;
    let mut random = || {
        state = state
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        state
    };

    for _ in 0..256 {
        let len = (random() as usize) % 65;
        let mut arguments = vec![0u8; len];
        for byte in &mut arguments {
            *byte = random() as u8;
        }
        let kind = match random() % 4 {
            0 => ArgumentKind::Draw,
            1 => ArgumentKind::DrawIndexed,
            2 => ArgumentKind::Dispatch,
            _ => ArgumentKind::DispatchMesh,
        };
        let stride = 4 + (random() % 61) as u32;
        let max_count = (random() % 8) as u32;
        let argument_offset = (random() % 8) * 4;
        let count_bytes = if random() & 1 == 0 {
            None
        } else {
            let len = (random() as usize) % 9;
            let mut bytes = vec![0u8; len];
            for byte in &mut bytes {
                *byte = random() as u8;
            }
            Some(bytes)
        };
        let count_buffer = count_bytes.as_ref().map(|bytes| Buffer {
            bytes,
            offset: (random() % 4) * 2,
        });

        let mut host = FakeList::default();
        let _ = execute_indirect(
            &mut host,
            signature(kind, stride),
            max_count,
            Buffer {
                bytes: &arguments,
                offset: argument_offset,
            },
            count_buffer,
        );
    }
}

#[test]
fn indirect_edge_cases_have_named_errors_and_never_call_host() {
    // The module contract requires a zero effective count to read no argument
    // bytes; malformed signature, offsets, and spans must fail before the host.
    let empty: [u8; 0] = [];
    let one_draw = [0u8; 16];
    let cases = [
        (
            "empty arguments with a nonzero request",
            signature(ArgumentKind::Draw, 16),
            1,
            Buffer {
                bytes: &empty,
                offset: 0,
            },
            None,
            "Err(Indirect(Truncated { needed: 16, have: 0 }))",
        ),
        (
            "requested count exceeds available argument records",
            signature(ArgumentKind::Draw, 16),
            2,
            Buffer {
                bytes: &one_draw,
                offset: 0,
            },
            None,
            "Err(Indirect(Truncated { needed: 32, have: 16 }))",
        ),
        (
            "stride does not meet the draw record size",
            signature(ArgumentKind::Draw, 12),
            1,
            Buffer {
                bytes: &one_draw,
                offset: 0,
            },
            None,
            "Err(Indirect(StrideTooSmall { stride: 12, minimum: 16 }))",
        ),
        (
            "unaligned stride",
            signature(ArgumentKind::Draw, 17),
            1,
            Buffer {
                bytes: &one_draw,
                offset: 0,
            },
            None,
            "Err(Indirect(Misaligned { what: \"stride\" }))",
        ),
    ];

    for (name, signature, max_count, arguments, count_buffer, expected) in cases {
        let mut host = FakeList::default();
        let result = execute_indirect(&mut host, signature, max_count, arguments, count_buffer);
        assert_eq!(format!("{result:?}"), expected, "{name}");
        assert!(host.calls.is_empty(), "{name} must not partially execute");
    }

    // A zero count requires a valid signature but no argument bytes.
    let count_zero = 0u32.to_le_bytes();
    let mut host = FakeList::default();
    execute_indirect(
        &mut host,
        signature(ArgumentKind::Draw, 16),
        1,
        Buffer {
            bytes: &empty,
            offset: 0,
        },
        Some(Buffer {
            bytes: &count_zero,
            offset: 0,
        }),
    )
    .unwrap();
    assert_eq!(host.calls.len(), 1);
    assert_eq!(host.calls[0].count, Some(0));

    // Microsoft ExecuteIndirect signatures support only documented argument
    // kinds; unknown enum values are rejected by the signature decoder.
    assert_eq!(
        ArgumentKind::try_from(99),
        Err(IndirectError::UnsupportedKind(99))
    );
}
