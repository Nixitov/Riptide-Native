//! Runtime side of the native translation pack.
//!
//! The offline builder (`riptide-render`'s `native_pack` bin) translates a
//! native container and writes the [`HostShader`] encoding under a key of the
//! console bytes, the pipeline state and the translator fingerprint. The
//! runtime only looks the entry up and decodes it; it never translates here.

use std::sync::{Mutex, OnceLock};

use riptide_pack::Pack;
use riptide_render::roots::native_pack_key;
use riptide_shader::emit::{HostShader, decode_host_shader};
use riptide_shader::native_programs;
use riptide_shader::{Container, FourCC, HwStage};

static PACK: OnceLock<Option<Mutex<Pack<'static>>>> = OnceLock::new();

fn pack() -> Option<&'static Mutex<Pack<'static>>> {
    PACK.get_or_init(|| {
        let path = std::env::var_os("RIPTIDE_NATIVE_PACK")?;
        let bytes = match std::fs::read(&path) {
            Ok(bytes) => bytes,
            Err(error) => {
                eprintln!(
                    "NATIVE-PACK read {} failed: {error}",
                    std::path::Path::new(&path).display()
                );
                return None;
            }
        };
        let bytes: &'static [u8] = Box::leak(bytes.into_boxed_slice());
        match Pack::parse(bytes) {
            Ok(pack) => {
                eprintln!(
                    "NATIVE-PACK loaded {} bytes from {}",
                    bytes.len(),
                    std::path::Path::new(&path).display()
                );
                Some(Mutex::new(pack))
            }
            Err(error) => {
                eprintln!(
                    "NATIVE-PACK parse {} failed: {error}",
                    std::path::Path::new(&path).display()
                );
                None
            }
        }
    })
    .as_ref()
}

/// The translated stage of a native container, or `None` when it has no
/// vertex/pixel/compute/mesh program.
fn native_stage(container: &[u8]) -> Option<HwStage> {
    let container = Container::parse(container).ok()?;
    let part = container
        .part(FourCC::DXIL)
        .or(container.part(FourCC::ACCC))?;
    let programs = native_programs(part.data).ok()?;
    programs
        .iter()
        .find(|program| {
            matches!(
                program.stage,
                HwStage::Vs | HwStage::Ps | HwStage::Cs | HwStage::Ms
            )
        })
        .map(|program| program.stage)
}

/// The hardware stage of a native container, for diagnostics that classify a
/// refused pipeline without translating it.
pub fn stage_of(container: &[u8]) -> Option<HwStage> {
    native_stage(container)
}

/// The pre-translated [`HostShader`] for this native container and pipeline
/// state, or a named reason why there is none.
pub fn translated(container: &[u8], node_mask: u32, flags: u32) -> Result<HostShader, String> {
    let stage = native_stage(container).ok_or_else(|| {
        "FSSM/XBCH native program has no vertex, pixel, compute or mesh stage".to_owned()
    })?;
    let key = native_pack_key(stage, container, node_mask, flags)
        .ok_or_else(|| format!("native stage {stage:?} has no pack key"))?;
    let key_hex: String = key.hash.iter().map(|byte| format!("{byte:02x}")).collect();
    if std::env::var_os("RIPTIDE_KEY_LOG").is_some() {
        let flags_bytes = riptide_render::roots::native_pack_flags(node_mask, flags);
        let fingerprint = riptide_shader::emit::translation_fingerprint();
        let fp_hex: String = fingerprint
            .iter()
            .take(16)
            .map(|byte| format!("{byte:02x}"))
            .collect();
        let flags_hex: String = flags_bytes
            .iter()
            .take(16)
            .map(|byte| format!("{byte:02x}"))
            .collect();
        eprintln!(
            "NATIVE-PACK runtime stage={stage:?} key={key_hex} debug_assertions={} fp={fp_hex} fp_len={} flags={flags_hex} flags_len={}",
            cfg!(debug_assertions),
            fingerprint.len(),
            flags_bytes.len()
        );
    }
    let Some(pack) = pack() else {
        return Err(format!(
            "native container {key_hex} has no translation: RIPTIDE_NATIVE_PACK is not set or the pack did not load"
        ));
    };
    let blob = {
        let mut pack = pack.lock().unwrap_or_else(|error| error.into_inner());
        match pack.lookup(&key) {
            Ok(blob) => blob.to_vec(),
            Err(error) => {
                return Err(format!(
                    "native container {key_hex} is not in the translation pack: {error}"
                ));
            }
        }
    };
    let host = decode_host_shader(&blob)
        .map_err(|error| format!("native container {key_hex} entry is malformed: {error}"))?;
    if let Err(diagnostics) = riptide_verify::verify_with_psv0(&host.dxil) {
        let first = diagnostics
            .first()
            .map(ToString::to_string)
            .unwrap_or_else(|| "no diagnostic".to_owned());
        return Err(format!(
            "native container {key_hex} entry does not verify: {first}"
        ));
    }
    Ok(host)
}
