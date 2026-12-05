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

#[cfg(test)]
mod tests {
    use std::ffi::OsString;
    use std::sync::MutexGuard;

    use super::*;

    /// Serializes the one test that changes `RIPTIDE_NATIVE_PACK`.
    static ENV_LOCK: Mutex<()> = Mutex::new(());

    fn lock_env() -> MutexGuard<'static, ()> {
        ENV_LOCK.lock().unwrap_or_else(|error| error.into_inner())
    }

    /// Puts `RIPTIDE_NATIVE_PACK` back when the test ends, including on panic.
    struct RestoreEnv(Option<OsString>);

    impl Drop for RestoreEnv {
        fn drop(&mut self) {
            if let Some(previous) = self.0.take() {
                // SAFETY: this module is the only code that reads the variable,
                // and the lock serializes the tests that touch it.
                unsafe { std::env::set_var("RIPTIDE_NATIVE_PACK", previous) };
            }
        }
    }

    /// An `ACCC` part holding one FSPX compute program: enough of the native
    /// format for [`native_programs`] to name its stage, with no code.
    fn fspx_part() -> Vec<u8> {
        const PACKET_LEN: usize = 0x1c;
        const RECORDS: usize = 0x18;
        let packet_at = 0x10 + 3 * 16;
        let code_at = packet_at + PACKET_LEN;
        let metadata_at = code_at;
        let mut metadata = vec![0u8; RECORDS + 32];
        let metadata_size = metadata.len() - 0x14;
        metadata[0..4].copy_from_slice(&0x403u32.to_le_bytes());
        metadata[4..8].copy_from_slice(&(metadata_size as u32).to_le_bytes());
        metadata[0x14] = 0x40;
        metadata[RECORDS] = 0x43; // the shader-hash record ends the list

        let mut part = Vec::new();
        part.extend_from_slice(b"FSPX");
        part.extend_from_slice(&1u32.to_le_bytes());
        part.extend_from_slice(&3u32.to_le_bytes());
        part.extend_from_slice(&0u32.to_le_bytes());
        for (kind, offset, size) in [
            (0u32, packet_at, PACKET_LEN),
            (6, code_at, 0),
            (7, metadata_at, metadata.len()),
        ] {
            part.extend_from_slice(&kind.to_le_bytes());
            part.extend_from_slice(&(offset as u32).to_le_bytes());
            part.extend_from_slice(&(size as u32).to_le_bytes());
            part.extend_from_slice(&0u32.to_le_bytes());
        }
        part.extend_from_slice(&[0u8; PACKET_LEN]);
        part.extend_from_slice(&metadata);
        part
    }

    #[test]
    fn native_stage_rejects_empty_and_malformed_containers() {
        assert_eq!(native_stage(&[]), None);
        assert_eq!(native_stage(b"DXBC"), None);

        let mut malformed = riptide_dxbc::build(&[(*b"SFI0", &[1, 2, 3, 4])]);
        let total = u32::from_le_bytes(malformed[0x18..0x1c].try_into().unwrap());
        malformed[0x18..0x1c].copy_from_slice(&(total + 1).to_le_bytes());
        assert!(Container::parse(&malformed).is_err());
        assert_eq!(native_stage(&malformed), None);
    }

    #[test]
    fn native_stage_rejects_a_container_without_dxil_or_accc() {
        let bytes = riptide_dxbc::build(&[(*b"SFI0", &[0; 4])]);
        assert!(Container::parse(&bytes).is_ok());
        assert_eq!(native_stage(&bytes), None);
    }

    #[test]
    fn translated_names_a_missing_stage() {
        match translated(&[], 0, 0) {
            Ok(_) => panic!("an empty container decoded a host shader"),
            Err(error) => assert_eq!(
                error,
                "FSSM/XBCH native program has no vertex, pixel, compute or mesh stage"
            ),
        }
    }

    #[test]
    fn translated_reports_an_unset_pack_for_a_stage_container() {
        let _guard = lock_env();
        // The pack OnceLock is process-wide and cannot be reset; fail loudly
        // if an earlier test has already reached it.
        assert!(PACK.get().is_none());
        let _restore = RestoreEnv(std::env::var_os("RIPTIDE_NATIVE_PACK"));
        // SAFETY: this module is the only code that reads the variable, and
        // the lock serializes the tests that touch it.
        unsafe { std::env::remove_var("RIPTIDE_NATIVE_PACK") };

        let part = fspx_part();
        let bytes = riptide_dxbc::build(&[(*b"ACCC", &part)]);
        assert_eq!(native_stage(&bytes), Some(HwStage::Cs));
        match translated(&bytes, 0, 0) {
            Ok(_) => panic!("a stage container decoded without a pack"),
            Err(error) => assert!(error.contains("RIPTIDE_NATIVE_PACK is not set"), "{error}"),
        }
    }
}
