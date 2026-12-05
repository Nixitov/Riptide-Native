//! Assemble four slot-67 console packets into an `ACCC` container and
//! translate it.
//!
//! Usage: `riptide-shader-fspx <pair0> <pair1> <pair2> <pair3> <out.accc>`
//!
//! The slot-67 `ConsolePipeline` description splits the program into four
//! packets (pipeline registers, hash, GFX10 code, metadata); this rebuilds the
//! `FSPX` form and wraps it in an `ACCC` part. The container and the emitted
//! PC DXIL go outside the repository (the title's bytes). Offline only.

use std::path::PathBuf;

/// A DXBC container with the given parts (the container parse does not need a
/// retail checksum; the offline pack builder recomputes it).
fn container(parts: &[(riptide_shader::FourCC, &[u8])]) -> Vec<u8> {
    let table = 0x20 + 4 * parts.len();
    let total = table + parts.iter().map(|(_, data)| 8 + data.len()).sum::<usize>();
    let mut out = Vec::with_capacity(total);
    out.extend_from_slice(b"DXBC");
    out.extend_from_slice(&[0; 16]);
    out.extend_from_slice(&1u16.to_le_bytes());
    out.extend_from_slice(&0u16.to_le_bytes());
    out.extend_from_slice(&(total as u32).to_le_bytes());
    out.extend_from_slice(&(parts.len() as u32).to_le_bytes());
    let mut offset = table;
    for (_, data) in parts {
        out.extend_from_slice(&(offset as u32).to_le_bytes());
        offset += 8 + data.len();
    }
    for (fourcc, data) in parts {
        out.extend_from_slice(&fourcc.0);
        out.extend_from_slice(&(data.len() as u32).to_le_bytes());
        out.extend_from_slice(data);
    }
    out
}

fn read(path: &PathBuf) -> Vec<u8> {
    match std::fs::read(path) {
        Ok(bytes) => bytes,
        Err(error) => {
            eprintln!("FSPX-READ {}: {error}", path.display());
            std::process::exit(2);
        }
    }
}

fn main() {
    let mut args = std::env::args_os().skip(1);
    let (Some(p0), Some(p1), Some(p2), Some(p3), Some(out)) = (
        args.next(),
        args.next(),
        args.next(),
        args.next(),
        args.next(),
    ) else {
        eprintln!("usage: riptide-shader-fspx <pair0> <pair1> <pair2> <pair3> <out.accc>");
        std::process::exit(2);
    };
    let (p0, p1, p2, p3, out) = (
        PathBuf::from(p0),
        PathBuf::from(p1),
        PathBuf::from(p2),
        PathBuf::from(p3),
        PathBuf::from(out),
    );
    let fspx =
        riptide_shader::native::fspx_from_packets(&read(&p0), &read(&p1), &read(&p2), &read(&p3));
    let container = container(&[(riptide_shader::FourCC::ACCC, &fspx)]);
    if let Err(error) = std::fs::write(&out, &container) {
        eprintln!("FSPX-WRITE {}: {error}", out.display());
        std::process::exit(2);
    }
    let program = match riptide_shader::native::native_programs(&fspx) {
        Ok(programs) => programs,
        Err(error) => {
            eprintln!("FSPX-PARSE {error}");
            std::process::exit(1);
        }
    };
    for program in program {
        println!(
            "FSPX program stage={:?} wave64={} vgprs={} threads={:?} code={}",
            program.stage,
            program.wave64,
            program.vgprs,
            match program.io {
                riptide_shader::native::StageIo::Cs(cs) => cs.threads,
                _ => [0, 0, 0],
            },
            program.code.len()
        );
    }
    match riptide_shader::emit::translate(&container) {
        Ok(host) => {
            let dxil = out.with_extension("dxil");
            if let Err(error) = std::fs::write(&dxil, &host.dxil) {
                eprintln!("FSPX-DXIL-WRITE {}: {error}", dxil.display());
                std::process::exit(2);
            }
            println!(
                "FSPX ok stage={:?} dxil={} user_data_dwords={} cbvs={:?} srvs={:?} uavs={:?} samplers={} static_samplers={} indexed_views={} out={}",
                host.stage,
                host.dxil.len(),
                host.user_data_dwords(),
                host.root_cbvs,
                host.root_srvs,
                host.root_uavs,
                host.samplers.len(),
                host.static_samplers.len(),
                host.root_indexed_views.len(),
                dxil.display()
            );
        }
        Err(error) => {
            eprintln!("FSPX-ERROR {error}");
            std::process::exit(1);
        }
    }
}
