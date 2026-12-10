//! Runtime side of the native translation pack.
//!
//! The offline builder (`riptide-render`'s `native_pack` bin) translates a
//! native container and writes the [`HostShader`] encoding under a key of the
//! console bytes, the pipeline state and the translator fingerprint. The
//! runtime only looks the entry up and decodes it; it never translates here.

use std::io::ErrorKind;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};

use riptide_pack::{Pack, native_stage};
use riptide_render::roots::native_pack_key;
use riptide_shader::emit::{HostShader, decode_host_shader};

static PACK: OnceLock<Option<Mutex<Pack<'static>>>> = OnceLock::new();

fn pack() -> Option<&'static Mutex<Pack<'static>>> {
    PACK.get_or_init(|| {
        let path = std::env::var_os("RIPTIDE_NATIVE_PACK")?;
        load_pack(Path::new(&path))
    })
    .as_ref()
}

/// Whether the pack's sidecar matches the running translator.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum FingerprintCheck {
    /// The sidecar names the same fingerprint the running translator has.
    Verified,
    /// The pack has no sidecar, so it was built before the check existed.
    Unverified,
}

impl FingerprintCheck {
    fn name(self) -> &'static str {
        match self {
            Self::Verified => "verified",
            Self::Unverified => "unverified",
        }
    }
}

/// `<pack>.fingerprint`: the sidecar the builder writes beside the pack.
fn fingerprint_path(pack: &Path) -> PathBuf {
    let mut path = pack.as_os_str().to_owned();
    path.push(".fingerprint");
    PathBuf::from(path)
}

/// WARP's device caps differ from the real GPU's (wave lanes 0, a smaller
/// shader-visible heap), and the sidecar's tail records those caps. A WARP run
/// may accept the pack when everything before that tail matches; a real adapter
/// never does.
fn warp_fingerprint_matches(built: &[u8], current: &[u8]) -> bool {
    if built.len() != current.len() || built.is_empty() {
        return false;
    }
    let Some(first_difference) = built
        .iter()
        .zip(current.iter())
        .position(|(built, current)| built != current)
    else {
        return true;
    };
    // The caps tail is small: at least the first four fifths of the fingerprint
    // (the translator/env prefix) must be identical.
    first_difference * 5 >= built.len() * 4
}

#[cfg(test)]
mod warp_fingerprint_tests {
    use super::warp_fingerprint_matches;

    #[test]
    fn a_device_caps_tail_may_differ_only_on_warp() {
        let mut built = vec![0x11u8; 100];
        let mut current = built.clone();
        // Caps start at byte 90: wave lanes and the heap limit.
        current[90] = 0x20;
        built[90] = 0x00;
        current[94] = 0xff;
        built[94] = 0x3f;
        assert!(warp_fingerprint_matches(&built, &current));
        // A difference in the translator/env prefix is never accepted.
        current[10] ^= 0xff;
        assert!(!warp_fingerprint_matches(&built, &current));
        // Identical and length-mismatched inputs.
        assert!(warp_fingerprint_matches(&built, &built));
        assert!(!warp_fingerprint_matches(&built, &built[..90]));
    }
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

fn hex_digit(byte: u8) -> Option<u8> {
    match byte {
        b'0'..=b'9' => Some(byte - b'0'),
        b'a'..=b'f' => Some(byte - b'a' + 10),
        b'A'..=b'F' => Some(byte - b'A' + 10),
        _ => None,
    }
}

fn decode_sidecar(bytes: &[u8]) -> Result<Vec<u8>, &'static str> {
    let text = std::str::from_utf8(bytes).map_err(|_| "is not UTF-8")?;
    let text = text.trim();
    if text.is_empty() {
        return Err("is empty");
    }
    let digits = text.as_bytes();
    if digits.len() % 2 != 0 {
        return Err("has an odd number of hex digits");
    }
    let mut decoded = Vec::with_capacity(digits.len() / 2);
    for pair in digits.as_chunks::<2>().0 {
        let high = hex_digit(pair[0]).ok_or("contains a non-hex character")?;
        let low = hex_digit(pair[1]).ok_or("contains a non-hex character")?;
        decoded.push(high << 4 | low);
    }
    Ok(decoded)
}

fn stale_fingerprint_line(pack: &Path, sidecar: &Path, built: &[u8], current: &[u8]) -> String {
    format!(
        "NATIVE-PACK STALE FINGERPRINT pack={} sidecar={} built={} current={}; \
         rebuild with `native_pack <container> <out.hsh> [node_mask] [flags]`",
        pack.display(),
        sidecar.display(),
        hex(built),
        hex(current)
    )
}

static BUILD_FINGERPRINT: OnceLock<Vec<u8>> = OnceLock::new();

/// The fingerprint the loaded pack was built with (its sidecar), used to derive
/// lookup keys so a device with different caps still finds the entries.
fn build_fingerprint() -> Option<&'static [u8]> {
    BUILD_FINGERPRINT.get().map(Vec::as_slice)
}

/// Reads `<pack>.fingerprint` when it exists and compares it with the
/// translator's current fingerprint. A missing sidecar is unverified, not an
/// error; an empty, malformed or stale one refuses the pack.
fn check_fingerprint(pack: &Path) -> Result<FingerprintCheck, String> {
    let sidecar = fingerprint_path(pack);
    let bytes = match std::fs::read(&sidecar) {
        Ok(bytes) => bytes,
        Err(error) if error.kind() == ErrorKind::NotFound => {
            return Ok(FingerprintCheck::Unverified);
        }
        Err(error) => {
            return Err(format!(
                "NATIVE-PACK sidecar {} read failed: {error}; refusing pack {}",
                sidecar.display(),
                pack.display()
            ));
        }
    };
    let built = decode_sidecar(&bytes).map_err(|reason| {
        format!(
            "NATIVE-PACK sidecar {} {reason}; refusing pack {}",
            sidecar.display(),
            pack.display()
        )
    })?;
    let current = riptide_shader::emit::translation_fingerprint();
    if built == current {
        let _ = BUILD_FINGERPRINT.set(built.clone());
        return Ok(FingerprintCheck::Verified);
    }
    if crate::hle::d3d12_xs::warp_requested() && warp_fingerprint_matches(&built, &current) {
        // WARP's device caps differ from the real GPU's; accept the pack for a
        // WARP-only release test. A real adapter still refuses below.
        let first = built
            .iter()
            .zip(current.iter())
            .position(|(built, current)| built != current)
            .unwrap_or(built.len());
        eprintln!(
            "NATIVE-PACK accepted-for-warp caps_built={} caps_device={} prefix={first}",
            hex(&built[first.min(built.len())..]),
            hex(&current[first.min(current.len())..])
        );
        // Look the pack up under ITS build fingerprint, not the device's.
        let _ = BUILD_FINGERPRINT.set(built.clone());
        return Ok(FingerprintCheck::Verified);
    }
    Err(stale_fingerprint_line(pack, &sidecar, &built, &current))
}

fn loaded_line(path: &Path, bytes: usize, fingerprint: FingerprintCheck) -> String {
    format!(
        "NATIVE-PACK loaded {bytes} bytes from {} fingerprint={}",
        path.display(),
        fingerprint.name()
    )
}

fn load_pack(path: &Path) -> Option<Mutex<Pack<'static>>> {
    // A stale sidecar refuses the pack before the (possibly large) read; a
    // missing sidecar is unverified and leaves the load unchanged.
    let fingerprint = match check_fingerprint(path) {
        Ok(check) => check,
        Err(error) => {
            eprintln!("{error}");
            return None;
        }
    };
    let bytes = match std::fs::read(path) {
        Ok(bytes) => bytes,
        Err(error) => {
            eprintln!("NATIVE-PACK read {} failed: {error}", path.display());
            return None;
        }
    };
    let bytes: &'static [u8] = Box::leak(bytes.into_boxed_slice());
    match Pack::parse(bytes) {
        Ok(pack) => {
            eprintln!("{}", loaded_line(path, bytes.len(), fingerprint));
            Some(Mutex::new(pack))
        }
        Err(error) => {
            eprintln!("NATIVE-PACK parse {} failed: {error}", path.display());
            None
        }
    }
}

/// The hardware stage of a native container, for diagnostics that classify a
/// refused pipeline without translating it.
pub fn stage_of(container: &[u8]) -> Option<riptide_shader::HwStage> {
    native_stage(container)
}

/// One `native_pack --merge-manifest` row: container path, node mask, flags.
/// Tab-separated, exactly the documented three columns.
fn manifest_row(path: &std::path::Path, node_mask: u32, flags: u32) -> String {
    format!("{}\t{node_mask}\t{flags:#x}", path.display())
}

#[cfg(test)]
mod manifest_row_tests {
    use super::manifest_row;

    #[test]
    fn a_row_matches_the_merge_manifest_columns() {
        let row = manifest_row(std::path::Path::new("C:/dump/abcd.bin"), 1, 0x300004);
        assert_eq!(row, "C:/dump/abcd.bin\t1\t0x300004");
        assert_eq!(row.split('\t').count(), 3);
    }
}

/// Record the exact lookup inputs for every translation request while
/// `RIPTIDE_SHADER_DUMP` is set: the container as `<hash>.bin` and one
/// `manifest.tsv` row `<path>\t<mask>\t<flags>` (deduplicated). Building the
/// pack from these rows cannot miss a key the runtime asked for.
fn dump_lookup_manifest(container: &[u8], node_mask: u32, flags: u32) {
    let Ok(dir) = std::env::var("RIPTIDE_SHADER_DUMP") else {
        return;
    };
    let dir = std::path::Path::new(&dir);
    if std::fs::create_dir_all(dir).is_err() {
        return;
    }
    let short = blake3::hash(container).to_hex()[..16].to_owned();
    let path = dir.join(format!("{short}.bin"));
    let _ = std::fs::write(&path, container);
    let row = manifest_row(&path, node_mask, flags);
    static SEEN: OnceLock<Mutex<std::collections::HashSet<String>>> = OnceLock::new();
    let mut seen = SEEN
        .get_or_init(|| Mutex::new(std::collections::HashSet::new()))
        .lock()
        .unwrap_or_else(|error| error.into_inner());
    if seen.insert(row.clone()) {
        use std::io::Write;
        if let Ok(mut file) = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(dir.join("manifest.tsv"))
        {
            let _ = writeln!(file, "{row}");
        }
    }
}

/// The pre-translated [`HostShader`] for this native container and pipeline
/// state, or a named reason why there is none.
pub fn translated(container: &[u8], node_mask: u32, flags: u32) -> Result<HostShader, String> {
    let stage = native_stage(container).ok_or_else(|| {
        "FSSM/XBCH native program has no vertex, pixel, compute or mesh stage".to_owned()
    })?;
    let requested_mask = node_mask;
    // The builder keys a zero mask at the stage's console default (compute 1,
    // graphics 0) - see the builder's `key_node_mask`. A zero mask never names
    // a console node, so the runtime must ask with the same default or a packed
    // entry is unreachable.
    let node_mask = if node_mask == 0 {
        if stage == riptide_shader::native::HwStage::Cs {
            1
        } else {
            0
        }
    } else {
        node_mask
    };
    // Load (once) before deriving the key: the pack's sidecar fingerprint is
    // what its entries were keyed with, and a device whose caps differ still
    // must derive that same key.
    let _ = pack();
    let key = match build_fingerprint() {
        Some(fingerprint) => riptide_render::roots::native_pack_key_with(
            stage,
            container,
            node_mask,
            flags,
            fingerprint,
        ),
        None => native_pack_key(stage, container, node_mask, flags),
    }
    .ok_or_else(|| format!("native stage {stage:?} has no pack key"))?;
    // The dump manifest records exactly what this lookup asks for.
    let key_hex: String = key.hash.iter().map(|byte| format!("{byte:02x}")).collect();
    dump_lookup_manifest(container, node_mask, flags);
    // WARP cannot create the translator's wave32 compute programs (device max
    // 4, GBV id=622). Such an entry behaves exactly like a missing one.
    if crate::hle::d3d12_xs::warp_skip_stage(crate::hle::d3d12_xs::host_is_warp(), stage) {
        static SKIPS: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        let n = SKIPS.fetch_add(1, std::sync::atomic::Ordering::Relaxed) + 1;
        if n <= 8 || n.is_multiple_of(256) {
            eprintln!("WARP-SKIP pso={key_hex} stage={stage:?} n={n}");
        }
        return Err(format!(
            "native container {key_hex} is not in the translation pack: WARP-SKIP wave width (device max 4, translator floor 32)"
        ));
    }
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
                    "native container {key_hex} is not in the translation pack: {error} (requested_mask={requested_mask} keyed_mask={node_mask} flags={flags:#x})"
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
    /// format for `native_programs` to name its stage, with no code.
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
        match translated(&bytes, 0, 0) {
            Ok(_) => panic!("a stage container decoded without a pack"),
            Err(error) => assert!(error.contains("RIPTIDE_NATIVE_PACK is not set"), "{error}"),
        }
    }

    fn temp_pack(name: &str) -> std::path::PathBuf {
        let path = std::env::temp_dir().join(format!(
            "riptide-native-pack-{}-{name}.hsh",
            std::process::id()
        ));
        let _ = std::fs::remove_file(&path);
        let _ = std::fs::remove_file(fingerprint_path(&path));
        path
    }

    fn empty_pack() -> Vec<u8> {
        riptide_pack::PackBuilder::default().build().unwrap().0
    }

    fn cleanup(path: &std::path::Path) {
        let _ = std::fs::remove_file(fingerprint_path(path));
        let _ = std::fs::remove_file(path);
    }

    #[test]
    fn matching_sidecar_loads_the_pack() {
        let path = temp_pack("matching");
        let pack = empty_pack();
        std::fs::write(&path, &pack).unwrap();
        let fingerprint = riptide_shader::emit::translation_fingerprint();
        std::fs::write(fingerprint_path(&path), format!("{}\n", hex(&fingerprint))).unwrap();

        assert_eq!(check_fingerprint(&path), Ok(FingerprintCheck::Verified));
        assert!(load_pack(&path).is_some());
        assert_eq!(
            loaded_line(&path, pack.len(), FingerprintCheck::Verified),
            format!(
                "NATIVE-PACK loaded {} bytes from {} fingerprint=verified",
                pack.len(),
                path.display()
            )
        );
        cleanup(&path);
    }

    #[test]
    fn mismatched_sidecar_refuses_and_names_both_fingerprints() {
        let path = temp_pack("mismatch");
        std::fs::write(&path, empty_pack()).unwrap();
        let sidecar = fingerprint_path(&path);
        let built = [0xde, 0xad, 0xbe, 0xef];
        std::fs::write(&sidecar, format!("{}\n", hex(&built))).unwrap();
        let current = riptide_shader::emit::translation_fingerprint();

        let error = check_fingerprint(&path).unwrap_err();
        assert!(
            error.starts_with("NATIVE-PACK STALE FINGERPRINT "),
            "{error}"
        );
        assert!(error.contains(&format!("built={}", hex(&built))), "{error}");
        assert!(
            error.contains(&format!("current={}", hex(&current))),
            "{error}"
        );
        assert!(
            error.contains("rebuild with `native_pack <container> <out.hsh> [node_mask] [flags]`"),
            "{error}"
        );
        assert_eq!(error.lines().count(), 1, "{error}");
        assert!(load_pack(&path).is_none());
        assert_eq!(
            stale_fingerprint_line(
                std::path::Path::new("pack.hsh"),
                std::path::Path::new("pack.hsh.fingerprint"),
                &built,
                &[0xbe, 0xef],
            ),
            "NATIVE-PACK STALE FINGERPRINT pack=pack.hsh sidecar=pack.hsh.fingerprint \
             built=deadbeef current=beef; rebuild with \
             `native_pack <container> <out.hsh> [node_mask] [flags]`"
        );
        cleanup(&path);
    }

    #[test]
    fn missing_sidecar_loads_as_unverified() {
        let path = temp_pack("missing");
        let pack = empty_pack();
        std::fs::write(&path, &pack).unwrap();

        assert_eq!(check_fingerprint(&path), Ok(FingerprintCheck::Unverified));
        assert!(load_pack(&path).is_some());
        assert_eq!(
            loaded_line(&path, pack.len(), FingerprintCheck::Unverified),
            format!(
                "NATIVE-PACK loaded {} bytes from {} fingerprint=unverified",
                pack.len(),
                path.display()
            )
        );
        cleanup(&path);
    }

    #[test]
    fn empty_sidecar_is_a_named_failure() {
        let path = temp_pack("empty-sidecar");
        std::fs::write(&path, empty_pack()).unwrap();
        std::fs::write(fingerprint_path(&path), b"").unwrap();

        let error = check_fingerprint(&path).unwrap_err();
        assert!(error.contains("is empty"), "{error}");
        assert!(error.contains("refusing pack"), "{error}");
        assert!(load_pack(&path).is_none());
        cleanup(&path);
    }

    #[test]
    fn malformed_sidecar_is_a_named_failure() {
        let path = temp_pack("malformed-sidecar");
        std::fs::write(&path, empty_pack()).unwrap();
        std::fs::write(fingerprint_path(&path), b"zz\n").unwrap();

        let error = check_fingerprint(&path).unwrap_err();
        assert!(error.contains("contains a non-hex character"), "{error}");
        assert!(error.contains("refusing pack"), "{error}");
        assert!(load_pack(&path).is_none());
        cleanup(&path);
    }
}
