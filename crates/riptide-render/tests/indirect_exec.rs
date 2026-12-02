use riptide_render::indirect::{ArgumentKind, IndirectRecord};
use riptide_render::indirect_exec::{
    BufferHandle, BufferView, CommandSignature, IndirectCall, IndirectExecError, IndirectList,
    SignatureHandle, execute_indirect, execute_indirect_with_contents,
};

#[derive(Debug, PartialEq, Eq)]
struct HostCall(
    SignatureHandle,
    u32,
    BufferHandle,
    u64,
    Option<(BufferHandle, u64)>,
);

#[derive(Default)]
struct FakeList(Vec<HostCall>);

impl IndirectList for FakeList {
    fn execute_indirect(
        &mut self,
        sig: SignatureHandle,
        max_count: u32,
        args: BufferHandle,
        args_offset: u64,
        count: Option<(BufferHandle, u64)>,
    ) {
        self.0
            .push(HostCall(sig, max_count, args, args_offset, count));
    }
}

const ARGUMENTS: BufferView = BufferView {
    handle: BufferHandle(8),
    size_bytes: 44,
};
const COUNT: BufferView = BufferView {
    handle: BufferHandle(9),
    size_bytes: 12,
};

fn draw_call() -> IndirectCall {
    IndirectCall {
        signature: CommandSignature::from_raw(SignatureHandle(11), 0, 20).unwrap(),
        max_count: 2,
        argument_buffer: ARGUMENTS,
        argument_offset: 4,
        count_buffer: Some((COUNT, 8)),
    }
}

#[test]
fn forwards_all_four_kinds_with_and_without_a_count_buffer() {
    for (kind, stride, id) in [
        (ArgumentKind::Draw, 16, 11),
        (ArgumentKind::DrawIndexed, 20, 12),
        (ArgumentKind::Dispatch, 12, 13),
        (ArgumentKind::DispatchMesh, 12, 14),
    ] {
        let signature =
            CommandSignature::from_raw(SignatureHandle(id), kind as u32, stride).unwrap();
        let mut list = FakeList::default();
        for count_buffer in [None, Some((COUNT, 8))] {
            execute_indirect(
                &mut list,
                IndirectCall {
                    signature,
                    max_count: 2,
                    argument_buffer: ARGUMENTS,
                    argument_offset: 4,
                    count_buffer,
                },
            )
            .unwrap();
        }
        assert_eq!(
            list.0,
            [
                HostCall(SignatureHandle(id), 2, BufferHandle(8), 4, None),
                HostCall(
                    SignatureHandle(id),
                    2,
                    BufferHandle(8),
                    4,
                    Some((BufferHandle(9), 8)),
                ),
            ]
        );
    }
}

#[test]
fn names_unsupported_raw_kinds() {
    assert_eq!(
        CommandSignature::from_raw(SignatureHandle(11), 3, 20),
        Err(IndirectExecError::UnsupportedKind(3))
    );
}

#[test]
fn rejects_invalid_metadata_before_calling_the_host() {
    let call = draw_call();
    let mut list = FakeList::default();
    for (call, error) in [
        (
            IndirectCall {
                signature: CommandSignature::from_raw(SignatureHandle(11), 0, 12).unwrap(),
                ..call
            },
            IndirectExecError::StrideTooSmall {
                stride: 12,
                minimum: 16,
            },
        ),
        (
            IndirectCall {
                signature: CommandSignature::from_raw(SignatureHandle(11), 0, 17).unwrap(),
                ..call
            },
            IndirectExecError::Misaligned { which: "stride" },
        ),
        (
            IndirectCall {
                argument_offset: 2,
                ..call
            },
            IndirectExecError::Misaligned {
                which: "argument offset",
            },
        ),
        (
            IndirectCall {
                count_buffer: Some((COUNT, 6)),
                ..call
            },
            IndirectExecError::Misaligned {
                which: "count offset",
            },
        ),
        (
            IndirectCall {
                argument_buffer: BufferView {
                    size_bytes: 43,
                    ..ARGUMENTS
                },
                ..call
            },
            IndirectExecError::Truncated {
                which: "argument buffer",
                needed: 44,
                have: 43,
            },
        ),
        (
            IndirectCall {
                count_buffer: Some((COUNT, 12)),
                ..call
            },
            IndirectExecError::Truncated {
                which: "count buffer",
                needed: 16,
                have: 12,
            },
        ),
        (
            IndirectCall {
                argument_offset: u64::MAX - 3,
                ..call
            },
            IndirectExecError::Overflow,
        ),
        (
            IndirectCall {
                count_buffer: Some((COUNT, u64::MAX - 3)),
                ..call
            },
            IndirectExecError::Overflow,
        ),
        (
            IndirectCall {
                max_count: 0,
                argument_offset: 48,
                ..call
            },
            IndirectExecError::Truncated {
                which: "argument buffer",
                needed: 48,
                have: 44,
            },
        ),
    ] {
        assert_eq!(execute_indirect(&mut list, call), Err(error));
        assert!(list.0.is_empty());
    }
}

#[test]
fn forwards_zero_as_a_validated_call_with_no_commands() {
    let mut list = FakeList::default();
    execute_indirect(
        &mut list,
        IndirectCall {
            max_count: 0,
            argument_offset: 44,
            ..draw_call()
        },
    )
    .unwrap();
    assert_eq!(
        list.0,
        [HostCall(
            SignatureHandle(11),
            0,
            BufferHandle(8),
            44,
            Some((BufferHandle(9), 8)),
        )]
    );
}

#[test]
fn accepts_a_host_argument_range_larger_than_32_bits() {
    let mut list = FakeList::default();
    execute_indirect(
        &mut list,
        IndirectCall {
            max_count: 0x4000_0000,
            argument_buffer: BufferView {
                size_bytes: 0x5_0000_0004,
                ..ARGUMENTS
            },
            count_buffer: None,
            ..draw_call()
        },
    )
    .unwrap();
    assert_eq!(
        list.0,
        [HostCall(
            SignatureHandle(11),
            0x4000_0000,
            BufferHandle(8),
            4,
            None
        )]
    );
}

#[test]
fn checks_available_contents_and_returns_decoded_records_before_forwarding() {
    let mut list = FakeList::default();
    let bytes: Vec<_> = [99_u32, 1, 2, 3, 4, 99]
        .into_iter()
        .flat_map(u32::to_le_bytes)
        .collect();
    assert_eq!(
        execute_indirect_with_contents(&mut list, draw_call(), &bytes, Some(1)).unwrap(),
        [IndirectRecord::Draw {
            vertex_count_per_instance: 1,
            instance_count: 2,
            start_vertex_location: 3,
            start_instance_location: 4,
        }]
    );
    assert_eq!(
        list.0,
        [HostCall(
            SignatureHandle(11),
            2,
            BufferHandle(8),
            4,
            Some((BufferHandle(9), 8)),
        )]
    );
    let mut list = FakeList::default();
    let call = IndirectCall {
        count_buffer: None,
        ..draw_call()
    };
    assert_eq!(
        execute_indirect_with_contents(&mut list, call, &[0; 44], None)
            .unwrap()
            .len(),
        2
    );
    assert_eq!(
        list.0,
        [HostCall(SignatureHandle(11), 2, BufferHandle(8), 4, None)]
    );
}

#[test]
fn strict_contents_errors_never_reach_the_host() {
    let mut list = FakeList::default();
    assert_eq!(
        execute_indirect_with_contents(&mut list, draw_call(), &[0; 44], Some(3)),
        Err(IndirectExecError::CountAboveMax { count: 3, max: 2 })
    );
    assert_eq!(
        execute_indirect_with_contents(&mut list, draw_call(), &[0; 23], Some(1)),
        Err(IndirectExecError::Truncated {
            which: "argument bytes",
            needed: 24,
            have: 23,
        })
    );
    for (count_buffer, count_value) in [(None, Some(1)), (draw_call().count_buffer, None)] {
        let call = IndirectCall {
            count_buffer,
            ..draw_call()
        };
        assert_eq!(
            execute_indirect_with_contents(&mut list, call, &[0; 44], count_value),
            Err(IndirectExecError::CountValueMismatch)
        );
    }
    assert_eq!(
        execute_indirect_with_contents(
            &mut list,
            IndirectCall {
                argument_buffer: BufferView {
                    size_bytes: 24,
                    ..ARGUMENTS
                },
                ..draw_call()
            },
            &[0; 24],
            Some(1)
        ),
        Err(IndirectExecError::Truncated {
            which: "argument buffer",
            needed: 44,
            have: 24,
        })
    );
    assert!(list.0.is_empty());
}

#[test]
fn deterministic_random_inputs_do_not_panic_or_forward_errors() {
    let mut state = 0x89_u32;
    let mut next = || {
        state = state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        state >> 24
    };
    let kinds = [0, 1, 2, 10, 105, 3];
    let mut saw_invalid = false;
    let mut saw_records = false;
    for _ in 0..4096 {
        let kind = kinds[next() as usize % kinds.len()];
        let stride = 12 + next() % 6 * 4 + u32::from(next() % 5 == 0);
        let signature = CommandSignature::from_raw(SignatureHandle(11), kind, stride);
        let Ok(signature) = signature else {
            assert_eq!(signature, Err(IndirectExecError::UnsupportedKind(kind)));
            continue;
        };
        let call = IndirectCall {
            signature,
            max_count: next() % 6,
            argument_offset: u64::from(next() % 5) * 4 + u64::from(next() % 5 == 0),
            argument_buffer: BufferView {
                size_bytes: u64::from(next()),
                ..ARGUMENTS
            },
            count_buffer: (next() % 2 == 0).then(|| (COUNT, u64::from(next() % 5) * 4)),
        };
        let count = call.count_buffer.map(|_| next() % 6);
        let mut bytes = [0; 128];
        bytes.fill_with(|| next() as u8);
        let mut host = FakeList::default();
        let mut checked = FakeList::default();
        let result = execute_indirect(&mut host, call);
        let checked_result = execute_indirect_with_contents(&mut checked, call, &bytes, count);
        assert_eq!(host.0.len(), usize::from(result.is_ok()));
        match checked_result {
            Ok(records) => {
                result.unwrap();
                assert_eq!(records.len(), count.unwrap_or(call.max_count) as usize);
                assert_eq!(checked.0, host.0);
                saw_records |= !records.is_empty();
            }
            Err(_) => {
                assert!(checked.0.is_empty());
                saw_invalid = true;
            }
        }
    }
    assert!(saw_invalid && saw_records);
}
