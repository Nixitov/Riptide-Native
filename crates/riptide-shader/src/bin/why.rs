//! Why one console container does not translate: the programs it holds, the
//! console offset the refusal names, and the decoded instructions around it.
//!
//! Usage: `riptide-shader-why <container>`
//!
//! Reads a file; opens no device. Prints the `ShaderError` first so a caller
//! can keep the reason, then the instruction at the failing offset with four
//! instructions either side, for every program whose code reaches the offset.

use std::path::PathBuf;

use riptide_shader::{Container, FourCC, gfx10, native_programs};

fn main() {
    let Some(input) = std::env::args_os().nth(1) else {
        eprintln!("usage: riptide-shader-why <container>");
        std::process::exit(2);
    };
    let input = PathBuf::from(input);
    let bytes = match std::fs::read(&input) {
        Ok(bytes) => bytes,
        Err(error) => {
            eprintln!("WHY-READ {}: {error}", input.display());
            std::process::exit(2);
        }
    };
    let error = match riptide_shader::emit::translate(&bytes) {
        Ok(host) => {
            println!("WHY ok stage={:?} dxil={}", host.stage, host.dxil.len());
            return;
        }
        Err(error) => error,
    };
    println!("WHY-ERROR {error}");
    let (offset, what) = match &error {
        riptide_shader::ShaderError::Unsupported { offset, what } => (*offset, *what),
        riptide_shader::ShaderError::Isa { offset, reason } => (*offset, *reason),
        _ => (0, ""),
    };
    let Ok(container) = Container::parse(&bytes) else {
        return;
    };
    let Some(part) = container
        .part(FourCC::DXIL)
        .or(container.part(FourCC::ACCC))
    else {
        return;
    };
    let Ok(programs) = native_programs(part.data) else {
        return;
    };
    println!("WHY-SITE {offset:#x} {what}");
    // The IR's own instruction at that offset: the lowering reads its offset,
    // so the instruction the refusal names is the one printed here.
    if let Some(program) = programs.first()
        && let Ok(p) = riptide_shader::ir::build(&program.code, program.wave64, program.vgprs)
    {
        for (b, block) in p.blocks.iter().enumerate() {
            for (i, inst) in block.insts.iter().enumerate() {
                if inst.machine.offset == offset {
                    println!(
                        "WHY-IR block={b} index={i} name={} fields={:?}",
                        inst.name(),
                        inst.fields
                    );
                }
            }
        }
    }
    for (index, program) in programs.iter().enumerate() {
        println!(
            "WHY-HAS {index} stage={:?} wave64={} code={} vgprs={}",
            program.stage,
            program.wave64,
            program.code.len(),
            program.vgprs
        );
        if offset >= program.code.len() {
            continue;
        }
        println!(
            "WHY-PROGRAM {index} stage={:?} wave64={} code={} layout={:?}",
            program.stage,
            program.wave64,
            program.code.len(),
            program.layout
        );
        let Ok(instructions) = gfx10::decode(&program.code) else {
            continue;
        };
        let at = instructions
            .iter()
            .position(|i| i.offset >= offset)
            .unwrap_or(instructions.len());
        let from = at.saturating_sub(6);
        let to = (at + 5).min(instructions.len());
        for (n, instruction) in instructions[from..to].iter().enumerate() {
            let mark = if from + n == at { ">" } else { " " };
            println!(
                "{mark}{:04x}: {} words={:08x?}",
                instruction.offset,
                instruction.text(program.wave64),
                instruction.words
            );
        }
    }
}
