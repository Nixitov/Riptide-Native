//! Compare a compute container's PSV0 declarations with a paired root signature.
//!
//! Usage: `audit_rootbind <compute.dxbc> <root-signature>`
//! The root signature can be a DXBC container with an RTS0 part or the RTS0
//! payload itself. Extra root registers are informational.

#![forbid(unsafe_code)]

use std::{
    collections::BTreeMap,
    env, fs,
    io::{self, Write},
    path::Path,
    process::ExitCode,
};

use riptide_dxbc::{Container, psv0::Psv0};
use riptide_dxil::{MdDef, Module};
use riptide_verify::verify_with_psv0;

fn main() -> ExitCode {
    let mut args = env::args_os().skip(1);
    let (Some(shader), Some(root), None) = (args.next(), args.next(), args.next()) else {
        eprintln!("Usage: audit_rootbind <compute.dxbc> <root-signature>");
        return ExitCode::from(2);
    };
    match run(Path::new(&shader), Path::new(&root), io::stdout().lock()) {
        Ok(true) => ExitCode::SUCCESS,
        Ok(false) => ExitCode::FAILURE,
        Err(error) => {
            eprintln!("audit_rootbind: {error}");
            ExitCode::FAILURE
        }
    }
}

fn run(shader_path: &Path, root_path: &Path, out: impl Write) -> Result<bool, String> {
    fn read(path: &Path) -> Result<Vec<u8>, String> {
        fs::read(path).map_err(|error| format!("Cannot read {}: {error}", path.display()))
    }
    let shader = read(shader_path)?;
    let root = read(root_path)?;
    audit(&shader, &root, out).map_err(|error| {
        format!(
            "{} (root signature {}): {error}",
            shader_path.display(),
            root_path.display()
        )
    })
}

// Half-open intervals avoid expanding descriptor arrays, including unbounded
// ranges, into individual registers. The exclusive end can be 2^32.
type Span = std::ops::Range<u64>;
type Slot = (char, u32);
type Coverage = BTreeMap<Slot, Vec<Span>>;
const REGISTER_END: u64 = u32::MAX as u64 + 1;

struct RootBindings {
    coverage: Coverage,
    table_ranges: Coverage,
    constants: Vec<RootConstants>,
}

struct RootConstants {
    register: u32,
    space: u32,
    count: u32,
}

fn audit(shader: &[u8], root: &[u8], mut out: impl Write) -> Result<bool, String> {
    let report = verify_with_psv0(shader).map_err(|diagnostics| {
        diagnostics
            .iter()
            .map(ToString::to_string)
            .collect::<Vec<_>>()
            .join("; ")
    })?;
    if report
        .module
        .shader_model
        .is_none_or(|model| model.stage != "cs")
    {
        return Err("This audit requires a compute container.".into());
    }
    let part = |tag: [u8; 4]| {
        let mut parts = report.parts.iter().filter(|part| part.fourcc == tag);
        match (parts.next(), parts.next()) {
            (Some(part), None) => Ok(&shader[part.offset + 8..][..part.size]),
            _ => Err(format!("Expected exactly one {} part.", tag.escape_ascii())),
        }
    };
    let psv = Psv0::parse(part(*b"PSV0")?).map_err(|error| error.to_string())?;
    let program = part(*b"DXIL")?;
    // The verifier checked both words and the bitcode extent above.
    let [offset, size] = words_at(program, 16)?;
    let module = Module::parse(&program[8 + offset as usize..][..size as usize])
        .map_err(|error| error.to_string())?;
    let names = resource_names(&module).ok_or("Cannot read DXIL resource names.")?;
    if names.len() != psv.resources().len() {
        return Err("The DXIL resource name count does not match PSV0.".into());
    }
    let root = root_bindings(root)?;
    let report_row = |out: &mut dyn Write, result, (class, space): Slot, span: Span, name: &str| {
        let first = span.start;
        let last = span.end - 1;
        let register = if first == last {
            format!("{class}{first}")
        } else {
            format!("{class}{first}-{class}{last}")
        };
        writeln!(out, "{result}\t{register} space{space}\t{name}")
    };
    let write_error = |error| format!("Cannot write the audit table: {error}");
    writeln!(out, "RESULT\tREGISTER\tRESOURCE").map_err(write_error)?;
    let mut declared = Coverage::new();
    let mut passed = true;
    for (index, (binding, name)) in psv.resources().iter().zip(names).enumerate() {
        // Typed views and UAVs with counters require a descriptor table.
        let (class, coverage) = match binding.resource_type {
            1 => ('s', &root.coverage),
            2 => ('b', &root.coverage),
            3 => ('t', &root.table_ranges),     // Typed SRV.
            4 | 5 => ('t', &root.coverage),     // Raw/structured SRV or acceleration structure.
            6 | 9 => ('u', &root.table_ranges), // Typed UAV or structured UAV with a counter.
            7 | 8 => ('u', &root.coverage),     // Raw/structured UAV without a counter.
            ty => return Err(format!("Unknown PSV0 resource type {ty}.")),
        };
        let slot = (class, binding.space);
        let span = u64::from(binding.lower_bound)..u64::from(binding.upper_bound) + 1;
        let name = name.map_or_else(
            || format!("<unnamed PSV0 record {index}>"),
            |name| name.escape_debug().to_string(),
        );
        for (covered, segment) in segments(span.clone(), spans(coverage, slot)) {
            passed &= covered;
            let result = if covered { "present" } else { "missing" };
            report_row(&mut out, result, slot, segment, &name).map_err(write_error)?;
        }
        declared.entry(slot).or_default().push(span);
    }
    merge_spans(&mut declared);
    for (slot, ranges) in root.coverage {
        for range in ranges {
            for (covered, segment) in segments(range, spans(&declared, slot)) {
                if !covered {
                    report_row(&mut out, "extra", slot, segment, "<root only>")
                        .map_err(write_error)?;
                }
            }
        }
    }
    if !root.constants.is_empty() {
        writeln!(out, "ROOT CONSTANTS\t32-BIT VALUES").map_err(write_error)?;
        for RootConstants {
            register,
            space,
            count,
        } in root.constants
        {
            writeln!(out, "b{register} space{space}\t{count}").map_err(write_error)?;
        }
    }
    Ok(passed)
}

fn resource_names(module: &Module) -> Option<Vec<Option<&str>>> {
    let Some((_, ids)) = module
        .metadata
        .named
        .iter()
        .find(|(name, _)| name == "dx.resources")
    else {
        return Some(Vec::new());
    };
    let node = |id: u32| match module.metadata.defs.get(id as usize)? {
        MdDef::Node(operands) | MdDef::DistinctNode(operands) => Some(operands.as_slice()),
        _ => None,
    };
    let [root] = ids.as_slice() else { return None };
    let [srv, uav, cbv, sampler] = *node(*root)? else {
        return None;
    };
    let mut names = Vec::new();
    // verify_with_psv0 checked that records match metadata in this order.
    for list in [cbv, sampler, srv, uav].into_iter().flatten() {
        for &entry in node(list)? {
            let name = node(entry?)?.get(2).copied().flatten();
            names.push(
                match name.and_then(|id| module.metadata.defs.get(id as usize)) {
                    Some(MdDef::String(name)) if !name.is_empty() => Some(name.as_str()),
                    _ => None,
                },
            );
        }
    }
    Some(names)
}

fn words_at<const N: usize>(bytes: &[u8], offset: u32) -> Result<[u32; N], &'static str> {
    let words = records(bytes, offset, 1, N * 4)?;
    Ok(std::array::from_fn(|i| {
        u32::from_le_bytes(words.as_chunks::<4>().0[i])
    }))
}

fn records(bytes: &[u8], offset: u32, count: u32, stride: usize) -> Result<&[u8], &'static str> {
    if count == 0 {
        return Ok(&[]);
    }
    let at = offset as usize;
    let size = (count as usize)
        .checked_mul(stride)
        .ok_or("Record table size overflows.")?;
    bytes
        .get(at..)
        .and_then(|tail| tail.get(..size))
        .ok_or("Truncated record table.")
}

fn root_bindings(bytes: &[u8]) -> Result<RootBindings, String> {
    let payload = if bytes.starts_with(b"DXBC") {
        let parts = Container::parse_parts(bytes).map_err(|error| error.to_string())?;
        let mut parts = parts.iter().filter(|part| part.fourcc == *b"RTS0");
        match (parts.next(), parts.next()) {
            (Some(part), None) => &bytes[part.data_range.clone()],
            _ => return Err("Expected exactly one RTS0 part in the root signature.".into()),
        }
    } else {
        bytes
    };
    parse_root_bindings(payload).map_err(|error| format!("RTS0: {error}"))
}

fn parse_root_bindings(payload: &[u8]) -> Result<RootBindings, &'static str> {
    // Serialized root signature offsets are relative to the RTS0 payload.
    let [version, count, params, sampler_count, samplers, _flags] = words_at(payload, 0)?;
    let (range_words, descriptor_words) = match version {
        1 => (5, 2), // Root signature 1.0.
        2 => (6, 3), // Root signature 1.1.
        _ => return Err("Unsupported root signature version."),
    };
    let mut coverage = Coverage::new();
    let mut table_ranges = Coverage::new();
    let mut constants = Vec::new();
    let add = |slots: &mut Coverage, class, space, first: u32, count| {
        let start = u64::from(first);
        let end = if count == u32::MAX {
            REGISTER_END
        } else {
            start + u64::from(count)
        };
        if end <= start || end > REGISTER_END {
            return Err("Invalid descriptor count or register range.");
        }
        slots.entry((class, space)).or_default().push(start..end);
        Ok(())
    };
    for param in records(payload, params, count, 12)?.as_chunks::<12>().0 {
        let [kind, visibility, offset] = words_at(param, 0)?;
        // Only ALL is visible to compute. The other values are stage-specific.
        match kind {
            0 => {
                let [count, offset] = words_at(payload, offset)?;
                let stride = range_words * 4;
                for range in records(payload, offset, count, stride)?.chunks_exact(stride) {
                    let [kind, count, first, space] = words_at(range, 0)?;
                    let class = match kind {
                        0 => 't',
                        1 => 'u',
                        2 => 'b',
                        3 => 's',
                        _ => return Err("Unknown descriptor range type."),
                    };
                    if visibility == 0 {
                        add(&mut table_ranges, class, space, first, count)?;
                    }
                }
            }
            1 => {
                let [register, space, count] = words_at(payload, offset)?;
                if visibility == 0 {
                    // The block covers one b register, not one register per value.
                    add(&mut coverage, 'b', space, register, 1)?;
                    constants.push(RootConstants {
                        register,
                        space,
                        count,
                    });
                }
            }
            2..=4 => {
                let descriptor = records(payload, offset, 1, descriptor_words * 4)?;
                let [register, space] = words_at(descriptor, 0)?;
                let class = ['b', 't', 'u'][kind as usize - 2];
                if visibility == 0 {
                    add(&mut coverage, class, space, register, 1)?;
                }
            }
            _ => return Err("Unknown root parameter type."),
        }
    }
    for sampler in records(payload, samplers, sampler_count, 52)?
        .as_chunks::<52>()
        .0
    {
        let [register, space, visibility] = words_at(sampler, 40)?;
        if visibility == 0 {
            add(&mut coverage, 's', space, register, 1)?;
        }
    }
    merge_spans(&mut table_ranges);
    for (&slot, ranges) in &table_ranges {
        coverage.entry(slot).or_default().extend_from_slice(ranges);
    }
    merge_spans(&mut coverage);
    Ok(RootBindings {
        coverage,
        table_ranges,
        constants,
    })
}

fn spans(coverage: &Coverage, slot: Slot) -> &[Span] {
    coverage.get(&slot).map_or(&[], Vec::as_slice)
}

fn merge_spans(coverage: &mut Coverage) {
    for ranges in coverage.values_mut() {
        ranges.sort_unstable_by_key(|range| range.start);
        let mut merged: Vec<Span> = Vec::new();
        for range in ranges.drain(..) {
            if let Some(last) = merged.last_mut()
                && range.start <= last.end
            {
                last.end = last.end.max(range.end);
            } else {
                merged.push(range);
            }
        }
        *ranges = merged;
    }
}

fn segments(mut range: Span, cover: &[Span]) -> impl Iterator<Item = (bool, Span)> {
    let mut index = cover.partition_point(|span| span.end <= range.start);
    std::iter::from_fn(move || {
        if range.is_empty() {
            return None;
        }
        let (present, end) = match cover.get(index) {
            Some(span) if span.start <= range.start => {
                index += 1;
                (true, range.end.min(span.end))
            }
            Some(span) => (false, range.end.min(span.start)),
            None => (false, range.end),
        };
        let segment = range.start..end;
        range.start = end;
        Some((present, segment))
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use riptide_dxbc::psv0::{
        ComputeResourceBinding, ComputeResourceKind, ResourceViewKind, RuntimeVersion,
    };
    use riptide_dxil_writer::{Module as Writer, Target, Term};

    const CS: &[u8] = include_bytes!("../../riptide-dxbc/tests/fixtures/cs_6_0.dxbc");

    fn words(values: impl IntoIterator<Item = u32>) -> Vec<u8> {
        values.into_iter().flat_map(u32::to_le_bytes).collect()
    }

    fn decode_hex(hex: &str) -> Vec<u8> {
        hex.lines()
            .flat_map(|line| (0..line.len()).step_by(2).map(move |i| &line[i..i + 2]))
            .map(|pair| u8::from_str_radix(pair, 16).unwrap())
            .collect()
    }

    fn compute(scratch_count: Option<u32>) -> Vec<u8> {
        compute_with_srv(scratch_count, ResourceViewKind::RawBuffer)
    }

    fn compute_with_srv(scratch_count: Option<u32>, srv_kind: ResourceViewKind) -> Vec<u8> {
        let mut module = Writer::default();
        let void = module.void();
        let ty = module.func_ty(void, vec![]);
        module.function("main", ty, None, true);
        let block = module.new_block();
        module.terminate(block, Term::Ret);

        let [zero, one, six, raw, srv_shape] = [0, 1, 6, 11, srv_kind as u32].map(|value| {
            let value = module.i32(value);
            module.md_value(value)
        });
        let cs = module.md_str("cs");
        let model = module.md_node(vec![Some(cs), Some(six), Some(zero)]);
        module.named_md("dx.shaderModel", vec![model]);
        let version = module.md_node(vec![Some(one), Some(zero)]);
        module.named_md("dx.version", vec![version]);
        module.named_md("dx.valver", vec![version]);

        let ty = module.named_struct("struct.Buffer", vec![]);
        let ptr = module.ptr(ty);
        let buffer = module.undef(ptr);
        let buffer = module.md_value(buffer);
        let scratch_size = module.i32(scratch_count.unwrap_or(1));
        let scratch_size = module.md_value(scratch_size);
        let [cbv, srv, uav0, uav1] = [
            ("Params", zero, zero, one, raw),
            ("Input", zero, zero, one, srv_shape),
            ("Output", zero, zero, one, raw),
            ("Scratch", one, one, scratch_size, raw),
        ]
        .map(|(name, id, register, size, shape)| {
            let name = module.md_str(name);
            module.md_node(
                [id, buffer, name, zero, register, size, shape]
                    .map(Some)
                    .to_vec(),
            )
        });
        let srv = module.md_node(vec![Some(srv)]);
        let mut uavs = vec![Some(uav0)];
        if scratch_count.is_some() {
            uavs.push(Some(uav1));
        }
        let uav = module.md_node(uavs);
        let cbv = module.md_node(vec![Some(cbv)]);
        let resources = module.md_node(vec![Some(srv), Some(uav), Some(cbv), None]);
        module.named_md("dx.resources", vec![resources]);

        let bitcode = module.write(Target::host());
        let size = u32::try_from(bitcode.len()).unwrap();
        let mut program = words([0x0005_0060, (24 + size) / 4, 0x4c49_5844, 0x100, 16, size]);
        program.extend(bitcode);
        let bytes = Container::parse(CS)
            .unwrap()
            .replace_part(*b"DXIL", &program)
            .unwrap();
        let uav = ComputeResourceKind::Uav {
            kind: ResourceViewKind::RawBuffer,
            has_counter: false,
            used_by_atomic64: false,
        };
        let binding = |kind, first_register, last_register| ComputeResourceBinding {
            kind,
            space: 0,
            first_register,
            last_register,
        };
        let mut bindings = vec![
            binding(ComputeResourceKind::ConstantBuffer, 0, 0),
            binding(ComputeResourceKind::Srv(srv_kind), 0, 0),
            binding(uav, 0, 0),
        ];
        if let Some(count) = scratch_count {
            // Scratch starts at u1, so the inclusive end equals the count.
            bindings.push(binding(uav, 1, count));
        }
        let psv =
            Psv0::build_compute_with_resources([1, 1, 1], RuntimeVersion::V0, "main", &bindings)
                .unwrap();
        Container::parse(&bytes)
            .unwrap()
            .replace_part(*b"PSV0", &psv.to_bytes())
            .unwrap()
    }

    fn root(scratch: u32, space: u32) -> Vec<u8> {
        // Root signature 1.1: root constants b0 and three root descriptors.
        words([
            2, 4, 24, 0, 120, 0, // Header.
            1, 0, 72, 3, 0, 84, 4, 0, 96, 4, 0, 108, // Parameters.
            0, 0, 19, 0, 0, 0, 0, 0, 0, scratch, space, 0, // Parameter payloads.
        ])
    }

    fn report(shader: &[u8], root: &[u8]) -> (bool, String) {
        let mut output = Vec::new();
        let passed = audit(shader, root, &mut output).expect("write the audit table");
        (passed, String::from_utf8(output).expect("UTF-8 table"))
    }

    #[test]
    fn texture_srv_requires_a_table_but_raw_buffer_accepts_a_root_descriptor() {
        let texture = compute_with_srv(None, ResourceViewKind::Texture2D);
        let raw = compute(None);
        let direct = root(1, 0);
        let mut table = direct.clone();
        // Replace the direct SRV at t0 with a one-entry SRV table.
        table[36..40].copy_from_slice(&0u32.to_le_bytes());
        table[84..92].copy_from_slice(&words([1, 120]));
        table.extend(words([0, 1, 0, 0, 0, 0]));

        for (shader, root, expected_pass, expected_row) in [
            (&texture, &table, true, "present\tt0 space0\tInput"),
            (&raw, &direct, true, "present\tt0 space0\tInput"),
            (&texture, &direct, false, "missing\tt0 space0\tInput"),
        ] {
            let (passed, report) = report(shader, root);
            assert_eq!(
                report.lines().find(|line| line.ends_with("\tInput")),
                Some(expected_row),
                "{report}"
            );
            assert_eq!(passed, expected_pass, "{report}");
        }
    }

    #[test]
    fn reports_call_48_bindings_and_dword_count_from_dxc_root_signature() {
        let root = decode_hex(include_str!("../tests/fixtures/call-48-root.dxbc.hex"));
        let rts0 = Container::parse_parts(&root)
            .unwrap()
            .into_iter()
            .find(|part| part.fourcc == *b"RTS0")
            .unwrap();
        assert_eq!(&root[rts0.data_range][..4], &1u32.to_le_bytes());
        let (passed, report) = report(&compute(Some(1)), &root);
        assert!(passed);
        assert_eq!(
            report.lines().collect::<Vec<_>>(),
            [
                "RESULT\tREGISTER\tRESOURCE",
                "present\tb0 space0\tParams",
                "present\tt0 space0\tInput",
                "present\tu0 space0\tOutput",
                "present\tu1 space0\tScratch",
                "ROOT CONSTANTS\t32-BIT VALUES",
                "b0 space0\t19",
            ],
        );
        print!("{report}");
    }

    #[test]
    fn names_exactly_one_missing_resource_and_one_extra_register_after_a_move() {
        let shader = compute(Some(1));
        for (register, space, extra) in [(2, 0, "u2 space0"), (1, 1, "u1 space1")] {
            let (passed, report) = report(&shader, &root(register, space));
            assert!(!passed, "{report}");
            let mismatches = report
                .lines()
                .filter(|line| line.starts_with("missing\t") || line.starts_with("extra\t"))
                .collect::<Vec<_>>();
            assert_eq!(
                mismatches,
                [
                    "missing\tu1 space0\tScratch",
                    &format!("extra\t{extra}\t<root only>"),
                ],
            );
            println!("{}", mismatches.join("\n"));
        }
    }

    #[test]
    fn b0_covers_only_the_cbv_when_all_three_classes_use_register_zero() {
        // Root signature 1.1 with only a CBV descriptor at b0 space0.
        let root = words([2, 1, 24, 0, 0, 0, 2, 0, 36, 0, 0, 0]);
        let (passed, report) = report(&compute(None), &root);
        assert!(!passed, "{report}");
        assert_eq!(
            report.lines().collect::<Vec<_>>(),
            [
                "RESULT\tREGISTER\tRESOURCE",
                "present\tb0 space0\tParams",
                "missing\tt0 space0\tInput",
                "missing\tu0 space0\tOutput",
            ],
        );
    }

    #[test]
    fn unbounded_psv_range_requires_coverage_through_the_last_register() {
        let (passed, report) = report(&compute(Some(u32::MAX)), &root(1, 0));
        assert!(!passed, "{report}");
        assert_eq!(
            report
                .lines()
                .filter(|line| line.ends_with("\tScratch"))
                .collect::<Vec<_>>(),
            [
                "present\tu1 space0\tScratch",
                "missing\tu2-u4294967295 space0\tScratch",
            ],
        );
    }

    #[test]
    fn reports_but_accepts_extra_root_bindings() {
        let mut root = root(1, 0);
        // Add a compute-visible static sampler at s3 in space4.
        root[12..16].copy_from_slice(&1u32.to_le_bytes());
        root.extend(words([0, 1, 1, 1, 0, 1, 1, 0, 0, 0, 3, 4, 0]));
        let (passed, report) = report(&compute(Some(1)), &root);
        assert!(passed);
        assert!(
            report
                .lines()
                .any(|line| line == "extra\ts3 space4\t<root only>"),
            "{report}"
        );
    }

    #[test]
    fn checks_descriptor_ranges_in_a_wrapped_root_signature() {
        let shader = decode_hex(include_str!("../tests/fixtures/cs-resources.dxbc.hex"));
        // Root signature 1.0: CBV b7 space1, UAV u2 space3, static sampler
        // s1 space2 and an SRV table for t4 onwards (shader needs t3-t4).
        let mut payload = words([
            1,
            3,
            24,
            1,
            104,
            0, // Header.
            2,
            0,
            60,
            4,
            0,
            68,
            0,
            0,
            76, // Parameters.
            7,
            1,
            2,
            3,
            1,
            84, // Parameter payloads.
            0,
            u32::MAX,
            4,
            2,
            0, // Unbounded SRV range.
        ]);
        payload.extend(words([0, 1, 1, 1, 0, 1, 1, 0, 0, 0, 1, 2, 0]));
        let size = u32::try_from(payload.len()).unwrap();
        let mut root = b"DXBC".to_vec();
        root.extend(words([0, 0, 0, 0, 1, size + 44, 1, 36]));
        root.extend(b"RTS0");
        root.extend(words([size]));
        root.extend(payload);

        let (passed, report) = report(&shader, &root);
        assert!(!passed);
        for (status, register) in [
            ("present", "b7 space1"),
            ("missing", "t3 space2"),
            ("present", "t4 space2"),
            ("present", "u2 space3"),
            ("extra", "t5-t4294967295 space2"),
        ] {
            assert!(
                report
                    .lines()
                    .any(|line| line.starts_with(&format!("{status}\t{register}\t"))),
                "{report}"
            );
        }
        assert!(
            report
                .lines()
                .any(|line| line == "present\ts1 space2\tsource_sampler"),
            "{report}"
        );
        assert_eq!(report.lines().count(), 7);
    }

    #[test]
    fn rejects_and_names_a_compute_container_without_psv0() {
        let mut shader = CS.to_vec();
        let psv = Container::parse_parts(CS)
            .unwrap()
            .into_iter()
            .find(|part| part.fourcc == *b"PSV0")
            .unwrap();
        // Retag the part so the compute container has no declared PSV0.
        shader[psv.header_offset..][..4].copy_from_slice(b"TEST");
        let digest = Container::retail_checksum(&shader).unwrap();
        shader[4..20].copy_from_slice(&digest);

        let dir = env::temp_dir().join(format!("audit-rootbind-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let shader_path = dir.join("compute-without-psv0.dxbc");
        let root_path = dir.join("matching.rts0");
        fs::write(&shader_path, shader).unwrap();
        fs::write(&root_path, root(1, 0)).unwrap();
        let result = run(&shader_path, &root_path, io::sink());
        fs::remove_dir_all(dir).unwrap();
        let error = result.unwrap_err();
        assert!(error.contains("compute-without-psv0.dxbc"), "{error}");
        assert!(
            error.contains("Psv0Missing: The compute stage cs has no PSV0 part"),
            "{error}"
        );
    }
}
