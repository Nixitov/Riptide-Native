//! Offline: translate one native console container and write a one-entry pack.
//!
//! Usage: `native_pack <container> <out.hsh> [node_mask] [flags]`
//!
//! This is the only place the front end translates a native container. The
//! runtime looks the entry up by the same key (`native_pack_key`) and decodes
//! the `HostShader`; it never translates.

use std::fmt::Write as _;
use std::io::{ErrorKind, Read as _};
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use riptide_pack::{PackBuilder, PackError, PipelineKey, Stage};
use riptide_render::host::HostWaves;
use riptide_render::roots::{
    native_pack_add_for_profile, native_pack_flags, native_pack_key_for_profile, native_pack_stage,
};
use riptide_shader::emit::{HostShader, encode_host_shader, translate};

/// The console node mask a stage's pack entries use when the command line does
/// not give a valid one. A single-GPU title addresses node 0 with bit `1`, and
/// `0` is not a valid console mask. The runtime keys every graphics entry at 0
/// and all of them resolve there, so graphics keep that value; compute entries
/// must use the mask the runtime queries.
fn default_node_mask(stage: Stage) -> u32 {
    if stage == Stage::Cs { 1 } else { 0 }
}

/// The key node mask for a stage: the requested mask when it is valid, or the
/// stage's console default. `0` never names a console node, so it selects the
/// default (compute 1, graphics 0).
fn key_node_mask(stage: Stage, requested: u32) -> u32 {
    if requested == 0 {
        default_node_mask(stage)
    } else {
        requested
    }
}

const HELP: &str = "\
usage: native_pack <container> <out.hsh> [node_mask] [flags]
       native_pack --merge <out.hsh> <existing.hsh> <container>...
       native_pack --merge-manifest [--allow-partial] <out.hsh> <existing.hsh> <manifest.tsv>
       native_pack --keys <manifest.tsv>
       native_pack --fingerprint [<pack.hsh> [<container> [node_mask] [flags]]]

Translate one native console container into a one-entry pack, merge packs,
or print the translation profile.

The translator bakes every VICTORY_* switch into the fingerprint and into the
emitted DXIL. Build the pack (and merge into it) with the same VICTORY_* values
the runtime uses, or the runtime refuses it as a stale fingerprint. native_pack
prints the values it bakes in on its first line.

  --fingerprint            Print the derived translation fingerprint as one line:
                           source-hash prefix, every VICTORY_* switch value,
                           host wave/RDNA, view-heap/raw-view/loop limits, and
                           the 16-byte fingerprint hex prefix with its length.
  <pack.hsh>               Also print the pack's first key prefix. Without a
                           source container the key cannot be re-derived, so
                           match=false.
  <container>              Also derive the key from this source container and
                           report match=true when it equals the pack's first key.
  [node_mask] [flags]      Key arguments for <container> (default 0 0).

  --merge                  Merge translated containers into an existing pack.

  --keys                   Print one line per manifest row and node mask (the
                           row's and 1): <container> <stage> <mask> <flags>
                           <key_hex>, using the same profile and flags as a
                           merge. For coverage checks against runtime misses.

  --merge-manifest rows are tab-separated: <container> <node_mask> <flags>
  [<expected-key>]. A row that cannot be parsed, read, translated or
  verified, or whose key does not match the expected column, makes the merge
  exit nonzero and no pack is written. --allow-partial writes the pack and
  exits 0 for a row that was parsed but failed or mismatched, so a historical
  partial merge can be reproduced; it does not rescue a malformed row.

Options:
  -h, --help               Print this help.
";

fn number(text: &str) -> Option<u32> {
    match text.strip_prefix("0x").or_else(|| text.strip_prefix("0X")) {
        Some(hex) => u32::from_str_radix(hex, 16).ok(),
        None => text.parse().ok(),
    }
}

fn parse_key_args(args: &[String]) -> Result<(u32, u32), &'static str> {
    if args.len() > 2 {
        return Err("NATIVE-PACK too many key arguments");
    }
    let parse = |index: usize| match args.get(index) {
        None => Ok(0),
        Some(value) => number(value).ok_or("NATIVE-PACK invalid key argument"),
    };
    Ok((parse(0)?, parse(1)?))
}

struct ProfileLine {
    source_prefix: String,
    switches: Vec<(String, Option<String>)>,
    wave: u32,
    rdna: u32,
    heap: u32,
    raw: u32,
    loops: u32,
    opt: u32,
    group_sync: u8,
    debug_assertions: bool,
    diagnostics: bool,
    hex: String,
    fingerprint_len: usize,
}

impl ProfileLine {
    fn render(&self) -> String {
        let switches = if self.switches.is_empty() {
            "-".to_owned()
        } else {
            self.switches
                .iter()
                .map(|(name, value)| match value {
                    Some(value) => format!("{name}={}", escape_switch(value)),
                    None => format!("{name}=<unset>"),
                })
                .collect::<Vec<_>>()
                .join(",")
        };
        format!(
            "NATIVE-PACK fingerprint source={} debug_assertions={} diagnostics={} \
             switches={switches} wave={} rdna={} heap={} raw={} loop={} opt={} group_sync={} \
             hex={} fp_len={}",
            self.source_prefix,
            self.debug_assertions,
            self.diagnostics,
            self.wave,
            self.rdna,
            self.heap,
            self.raw,
            self.loops,
            self.opt,
            self.group_sync,
            self.hex,
            self.fingerprint_len
        )
    }
}

struct PackLine {
    stage: Option<riptide_pack::Stage>,
    first: Option<String>,
    key: Option<String>,
    matches: bool,
}

impl PackLine {
    fn render(&self) -> String {
        let stage = self
            .stage
            .map_or_else(|| "-".to_owned(), |stage| stage.name().to_owned());
        format!(
            "NATIVE-PACK pack stage={stage} first={} key={} match={}",
            self.first.as_deref().unwrap_or("-"),
            self.key.as_deref().unwrap_or("-"),
            self.matches
        )
    }
}

fn hex(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        write!(&mut out, "{byte:02x}").expect("writing to a String is infallible");
    }
    out
}

fn prefix(hash: &[u8; 32]) -> String {
    hex(&hash[..8])
}

/// `<pack>.fingerprint`: the sidecar the loader reads before it uses a pack.
fn fingerprint_path(output: &Path) -> PathBuf {
    let mut path = output.as_os_str().to_owned();
    path.push(".fingerprint");
    PathBuf::from(path)
}

/// Write the translator fingerprint the pack's entries were keyed with, as one
/// hex line beside the pack. The loader compares it with its own fingerprint
/// and refuses a pack built by another translator.
fn write_fingerprint_sidecar(output: &Path) -> Result<(), String> {
    let path = fingerprint_path(output);
    let fingerprint = riptide_shader::emit::translation_fingerprint();
    let mut contents = hex(&fingerprint);
    contents.push('\n');
    std::fs::write(&path, contents)
        .map_err(|error| format!("NATIVE-PACK write {}: {error}", path.display()))?;
    eprintln!(
        "NATIVE-PACK fingerprint sidecar={} fp_len={}",
        path.display(),
        fingerprint.len()
    );
    Ok(())
}

fn hex_digit(byte: u8) -> Option<u8> {
    match byte {
        b'0'..=b'9' => Some(byte - b'0'),
        b'a'..=b'f' => Some(byte - b'a' + 10),
        b'A'..=b'F' => Some(byte - b'A' + 10),
        _ => None,
    }
}

fn decode_fingerprint_sidecar(bytes: &[u8]) -> Result<Vec<u8>, &'static str> {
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

/// A merge copies the existing entries under their old keys, so it must not
/// stamp them with the current fingerprint unless the existing pack was built
/// with it. A missing sidecar cannot be verified and is refused, not assumed.
fn check_merge_source(existing: &Path) -> Result<(), String> {
    let sidecar = fingerprint_path(existing);
    let built = match std::fs::read(&sidecar) {
        Ok(bytes) => decode_fingerprint_sidecar(&bytes).map_err(|reason| {
            format!(
                "NATIVE-PACK merge refused: existing pack {} sidecar {} {reason}; \
                 rebuild it with `native_pack <container> <out.hsh> [node_mask] [flags]` before merging",
                existing.display(),
                sidecar.display()
            )
        })?,
        Err(error) if error.kind() == ErrorKind::NotFound => {
            return Err(format!(
                "NATIVE-PACK merge refused: existing pack {} has no fingerprint sidecar; \
                 rebuild it with `native_pack <container> <out.hsh> [node_mask] [flags]` before merging",
                existing.display()
            ));
        }
        Err(error) => {
            return Err(format!(
                "NATIVE-PACK merge refused: existing pack {} sidecar {} read failed: {error}",
                existing.display(),
                sidecar.display()
            ));
        }
    };
    let current = riptide_shader::emit::translation_fingerprint();
    if built == current {
        return Ok(());
    }
    Err(format!(
        "NATIVE-PACK merge refused: existing pack {} was built with fingerprint {} \
         but the current fingerprint is {}; rebuild it with \
         `native_pack <container> <out.hsh> [node_mask] [flags]` before merging",
        existing.display(),
        hex(&built),
        hex(&current)
    ))
}

/// Bytes at the end of [`riptide_shader::emit::translation_fingerprint`] that
/// follow the switches: wave, RDNA, heap, raw views, loop limit, group sync,
/// shader optimisations.
const FINGERPRINT_TAIL: usize = 4 + 4 + 4 + 4 + 4 + 1 + 4;

/// The `.hsh` v1 header and first directory entry
/// (`crates/riptide-pack/src/lib.rs`, format table). `--fingerprint` reads only
/// these bytes so it can name the first key without reading or walking the
/// whole pack. Structural checks beyond the header and that entry belong to
/// [`riptide_pack::PackReader`], which the build and merge paths keep using.
const PACK_MAGIC: &[u8; 4] = b"HSH\0";
const PACK_VERSION: u32 = 1;
const PACK_HEADER_LEN: usize = 44;
const PACK_ENTRY_LEN: usize = 81;
const PACK_KEY_LEN: usize = 32;
const PACK_STAGE_OFFSET: usize = 32;

fn first_pack_key(path: &Path) -> Result<Option<PipelineKey>, String> {
    let mut file = std::fs::File::open(path)
        .map_err(|error| format!("NATIVE-PACK open {}: {error}", path.display()))?;
    let mut header = [0; PACK_HEADER_LEN];
    file.read_exact(&mut header)
        .map_err(|error| format!("NATIVE-PACK read {}: {error}", path.display()))?;
    if &header[..4] != PACK_MAGIC {
        return Err(format!(
            "NATIVE-PACK open {}: invalid pack magic",
            path.display()
        ));
    }
    let version = u32::from_le_bytes(header[4..8].try_into().expect("fixed version width"));
    if version != PACK_VERSION {
        return Err(format!(
            "NATIVE-PACK open {}: unsupported pack version {version}",
            path.display()
        ));
    }
    let count = u32::from_le_bytes(header[8..12].try_into().expect("fixed count width"));
    if count == 0 {
        return Ok(None);
    }
    let mut entry = [0; PACK_ENTRY_LEN];
    file.read_exact(&mut entry)
        .map_err(|error| format!("NATIVE-PACK read {}: {error}", path.display()))?;
    let hash: [u8; PACK_KEY_LEN] = entry[..PACK_KEY_LEN].try_into().expect("fixed key width");
    let stage = riptide_pack::Stage::ALL
        .get(usize::from(entry[PACK_STAGE_OFFSET]))
        .copied()
        .ok_or_else(|| {
            format!(
                "NATIVE-PACK open {}: invalid stage {}",
                path.display(),
                entry[PACK_STAGE_OFFSET]
            )
        })?;
    Ok(Some(PipelineKey { hash, stage }))
}

/// Split the fingerprint into the fields the one-line profile prints: the
/// translator's source hash, the diagnostics and debug profile flags, and every
/// switch name and value it encoded. The fingerprint is the only public copy of
/// those build-time values.
fn fingerprint_parts(fingerprint: &[u8]) -> (String, bool, bool, Vec<(String, Option<String>)>) {
    let source_len = fingerprint
        .iter()
        .position(|byte| !byte.is_ascii_hexdigit())
        .unwrap_or(0);
    let source = String::from_utf8_lossy(&fingerprint[..source_len]).into_owned();
    let diagnostics = fingerprint.get(source_len).is_some_and(|byte| *byte != 0);
    let debug_assertions = fingerprint
        .get(source_len + 1)
        .is_some_and(|byte| *byte != 0);
    let switches_start = source_len + 2;
    let switches_end = fingerprint.len().saturating_sub(FINGERPRINT_TAIL);
    let switches = if switches_start <= switches_end {
        parse_switches(&fingerprint[switches_start..switches_end])
    } else {
        Vec::new()
    };
    (source, debug_assertions, diagnostics, switches)
}

/// Keep an environment value on the one-line comma-separated switch list.
fn escape_switch(value: &str) -> String {
    let mut out = String::with_capacity(value.len());
    for character in value.chars() {
        match character {
            '\\' => out.push_str("\\\\"),
            ',' => out.push_str("\\,"),
            ' ' => out.push_str("\\x20"),
            character if character.is_ascii_graphic() => out.push(character),
            character => out.extend(character.escape_default()),
        }
    }
    out
}

/// One line naming the `VICTORY_*` switches this process bakes into the
/// fingerprint, and so into every entry key. An unset switch is not named.
fn env_line(switches: &[(String, Option<String>)]) -> String {
    let set: Vec<String> = switches
        .iter()
        .filter_map(|(name, value)| {
            value
                .as_ref()
                .map(|value| format!("{name}={}", escape_switch(value)))
        })
        .collect();
    if set.is_empty() {
        "NATIVE-PACK env switches=(none)".to_owned()
    } else {
        format!("NATIVE-PACK env switches={}", set.join(","))
    }
}

fn parse_switches(bytes: &[u8]) -> Vec<(String, Option<String>)> {
    bytes
        .split(|byte| *byte == 0)
        .filter(|field| !field.is_empty())
        .filter_map(|field| {
            let equals = field.iter().position(|byte| *byte == b'=')?;
            let name = String::from_utf8_lossy(&field[..equals]).into_owned();
            let value = &field[equals + 1..];
            let value = if value.is_empty() {
                None
            } else {
                Some(String::from_utf8_lossy(value).into_owned())
            };
            Some((name, value))
        })
        .collect()
}

#[derive(Debug, PartialEq, Eq)]
enum Command {
    Single {
        input: PathBuf,
        output: PathBuf,
        node_mask: u32,
        pso_flags: u32,
    },
    Merge {
        output: PathBuf,
        existing: PathBuf,
        containers: Vec<String>,
    },
    MergeManifest {
        output: PathBuf,
        existing: PathBuf,
        manifest: PathBuf,
        allow_partial: bool,
    },
    Fingerprint {
        pack: Option<PathBuf>,
        source: Option<PathBuf>,
        node_mask: u32,
        pso_flags: u32,
    },
    Keys {
        manifest: PathBuf,
    },
    Help,
}

fn parse_fingerprint(args: impl Iterator<Item = String>) -> Result<Command, &'static str> {
    let args: Vec<_> = args.collect();
    if args.iter().any(|arg| arg == "--help" || arg == "-h") {
        return Ok(Command::Help);
    }
    if args.len() > 4 {
        return Err(
            "usage: native_pack --fingerprint [<pack.hsh> [<container> [node_mask] [flags]]]",
        );
    }
    let mut paths = args.into_iter();
    let pack = paths.next().map(PathBuf::from);
    let source = paths.next().map(PathBuf::from);
    let key_args: Vec<_> = paths.collect();
    let (node_mask, pso_flags) = parse_key_args(&key_args)?;
    Ok(Command::Fingerprint {
        pack,
        source,
        node_mask,
        pso_flags,
    })
}

fn parse_args(args: impl Iterator<Item = String>) -> Result<Command, &'static str> {
    let mut args = args.peekable();
    if args.next_if(|arg| arg == "--help" || arg == "-h").is_some() {
        return Ok(Command::Help);
    }
    if args.next_if(|arg| arg == "--fingerprint").is_some() {
        return parse_fingerprint(args);
    }
    if args.next_if(|arg| arg == "--merge").is_some() {
        let (Some(output), Some(existing)) = (args.next(), args.next()) else {
            return Err("usage: native_pack --merge <out.hsh> <existing.hsh> <container>...");
        };
        return Ok(Command::Merge {
            output: output.into(),
            existing: existing.into(),
            containers: args.collect(),
        });
    }
    if args.next_if(|arg| arg == "--keys").is_some() {
        let Some(manifest) = args.next() else {
            return Err("usage: native_pack --keys <manifest.tsv>");
        };
        return Ok(Command::Keys {
            manifest: manifest.into(),
        });
    }
    if args.next_if(|arg| arg == "--merge-manifest").is_some() {
        let rest: Vec<String> = args.collect();
        let allow_partial = rest.iter().any(|arg| arg == "--allow-partial");
        let positional: Vec<&String> = rest
            .iter()
            .filter(|arg| *arg != "--allow-partial")
            .collect();
        if positional.len() != 3 {
            return Err(
                "usage: native_pack --merge-manifest [--allow-partial] <out.hsh> <existing.hsh> <manifest.tsv>",
            );
        }
        return Ok(Command::MergeManifest {
            output: positional[0].into(),
            existing: positional[1].into(),
            manifest: positional[2].into(),
            allow_partial,
        });
    }

    let (Some(input), Some(output)) = (args.next(), args.next()) else {
        return Err("usage: native_pack <container> <out.hsh> [node_mask] [flags]");
    };
    let key_args: Vec<_> = args.collect();
    let (node_mask, pso_flags) = parse_key_args(&key_args)?;
    Ok(Command::Single {
        input: input.into(),
        output: output.into(),
        node_mask,
        pso_flags,
    })
}

fn canonical(path: &Path) -> Result<PathBuf, String> {
    std::fs::canonicalize(path)
        .map_err(|error| format!("NATIVE-PACK resolve {}: {error}", path.display()))
}

fn canonical_output(path: &Path) -> Result<PathBuf, String> {
    if path.exists() {
        return canonical(path);
    }
    let parent = path
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    let parent = canonical(parent)?;
    path.file_name()
        .map(|name| parent.join(name))
        .ok_or_else(|| format!("NATIVE-PACK output has no file name: {}", path.display()))
}

fn reject_aliases(command: &Command) -> Result<(), String> {
    match command {
        Command::Keys { .. } => {}
        Command::Single { input, output, .. } => {
            let input = canonical(input)?;
            if input == canonical_output(output)? {
                return Err(format!(
                    "NATIVE-PACK input {} resolves to the output",
                    input.display()
                ));
            }
        }
        Command::Merge {
            output,
            existing,
            containers,
        } => {
            let output_path = canonical_output(output)?;
            let existing_path = canonical(existing)?;
            if output_path == existing_path {
                return Err(format!(
                    "NATIVE-PACK output {} resolves to the existing pack",
                    output_path.display()
                ));
            }
            for container in containers {
                if output_path == canonical(Path::new(container))? {
                    return Err(format!(
                        "NATIVE-PACK output {} resolves to input {container}",
                        output_path.display()
                    ));
                }
            }
        }
        Command::MergeManifest {
            output,
            existing,
            manifest,
            ..
        } => {
            let output_path = canonical_output(output)?;
            let existing_path = canonical(existing)?;
            if output_path == existing_path {
                return Err(format!(
                    "NATIVE-PACK output {} resolves to the existing pack",
                    output_path.display()
                ));
            }
            if output_path == canonical(manifest)? {
                return Err(format!(
                    "NATIVE-PACK output {} resolves to the manifest",
                    output_path.display()
                ));
            }
            let text = std::fs::read_to_string(manifest).map_err(|error| {
                format!("NATIVE-PACK read manifest {}: {error}", manifest.display())
            })?;
            // A malformed row is a named error here too, before the merge reads
            // any container or can write an output pack.
            let rows = parse_manifest(&text).map_err(|error| format!("NATIVE-PACK {error}"))?;
            // A row that cannot be canonicalized is reported by the merge
            // itself; only an existing container can be overwritten by the
            // output.
            for row in rows {
                let Ok(row_path) = canonical(&row.input) else {
                    continue;
                };
                if output_path == row_path {
                    return Err(format!(
                        "NATIVE-PACK output {} resolves to input {}",
                        output_path.display(),
                        row.input.display()
                    ));
                }
            }
        }
        Command::Fingerprint { .. } | Command::Help => {}
    }
    Ok(())
}

fn log_key(stage: riptide_pack::Stage, key: riptide_pack::PipelineKey, flags: &[u8]) {
    let fingerprint = riptide_shader::emit::translation_fingerprint();
    let key_hex: String = key.hash.iter().map(|byte| format!("{byte:02x}")).collect();
    let fp_hex: String = fingerprint
        .iter()
        .take(16)
        .map(|byte| format!("{byte:02x}"))
        .collect();
    let flags_hex: String = flags
        .iter()
        .take(16)
        .map(|byte| format!("{byte:02x}"))
        .collect();
    eprintln!(
        "NATIVE-PACK key stage={stage:?} key={key_hex} debug_assertions={} fp={fp_hex} fp_len={} flags={flags_hex} flags_len={}",
        cfg!(debug_assertions),
        fingerprint.len(),
        flags.len()
    );
}

fn main() -> ExitCode {
    run(std::env::args().skip(1))
}

fn run(args: impl Iterator<Item = String>) -> ExitCode {
    let args: Vec<String> = args.collect();
    if args.iter().any(|arg| arg == "--help" || arg == "-h") {
        print!("{HELP}");
        return ExitCode::SUCCESS;
    }
    let command = match parse_args(args.into_iter()) {
        Ok(command) => command,
        Err(error) => {
            eprintln!("{error}");
            return ExitCode::from(2);
        }
    };
    if let Command::Help = command {
        println!("{HELP}");
        return ExitCode::SUCCESS;
    }
    let baked = riptide_shader::emit::translation_fingerprint();
    let (_, _, _, switches) = fingerprint_parts(&baked);
    eprintln!("{}", env_line(&switches));
    if let Command::Fingerprint {
        pack,
        source,
        node_mask,
        pso_flags,
    } = command
    {
        if let Err(error) = fingerprint(pack, source, node_mask, pso_flags) {
            eprintln!("{error}");
            return ExitCode::from(2);
        }
        return ExitCode::SUCCESS;
    }
    if let Err(error) = reject_aliases(&command) {
        eprintln!("{error}");
        return ExitCode::from(2);
    }
    match command {
        Command::Single {
            input,
            output,
            node_mask,
            pso_flags,
        } => single_pack(input, output, node_mask, pso_flags),
        Command::Merge {
            output,
            existing,
            containers,
        } => merge_packs(output, existing, containers),
        Command::MergeManifest {
            output,
            existing,
            manifest,
            allow_partial,
        } => return merge_manifest(output, existing, manifest, allow_partial),
        Command::Keys { manifest } => return keys(manifest),
        Command::Fingerprint { .. } | Command::Help => unreachable!("handled above"),
    }
    ExitCode::SUCCESS
}

fn profile_line(fingerprint: &[u8]) -> ProfileLine {
    let (source_hash, debug_assertions, diagnostics, switches) = fingerprint_parts(fingerprint);
    let host = riptide_shader::emit::host_settings();
    ProfileLine {
        source_prefix: source_hash.chars().take(16).collect(),
        switches,
        wave: host[0],
        heap: host[1],
        raw: host[2],
        rdna: host[3],
        loops: riptide_shader::emit::loop_limit(),
        opt: riptide_shader::emit::shader_opt(),
        group_sync: riptide_shader::emit::group_sync(),
        debug_assertions,
        diagnostics,
        hex: hex(&fingerprint[..fingerprint.len().min(16)]),
        fingerprint_len: fingerprint.len(),
    }
}

fn fingerprint(
    pack: Option<PathBuf>,
    source: Option<PathBuf>,
    node_mask: u32,
    pso_flags: u32,
) -> Result<(), String> {
    if apply_default_profile().is_none() {
        eprintln!("NATIVE-PACK host unknown; fingerprint keeps no host wave limit");
    }
    let fingerprint = riptide_shader::emit::translation_fingerprint();
    println!("{}", profile_line(&fingerprint).render());

    let Some(pack) = pack else {
        return Ok(());
    };
    let Some(entry) = first_pack_key(&pack)? else {
        println!(
            "{}",
            PackLine {
                stage: None,
                first: None,
                key: None,
                matches: false,
            }
            .render()
        );
        return Ok(());
    };
    let first = prefix(&entry.hash);
    let (key, matches) = match source {
        None => (None, false),
        Some(source) => {
            let container = std::fs::read(&source)
                .map_err(|error| format!("NATIVE-PACK read {}: {error}", source.display()))?;
            let flags = native_pack_flags(key_node_mask(entry.stage, node_mask), pso_flags);
            let derived = PipelineKey::derive(entry.stage, &container, &flags);
            (Some(prefix(&derived.hash)), derived.hash == entry.hash)
        }
    };
    println!(
        "{}",
        PackLine {
            stage: Some(entry.stage),
            first: Some(first),
            key,
            matches,
        }
        .render()
    );
    Ok(())
}

fn merge_packs(output: PathBuf, existing: PathBuf, containers: Vec<String>) {
    // The translated entries join the pack key with the host's wave limit, and
    // the runtime derives the same limit from its adapter, so the offline pack
    // must be built for the host it will run on.
    let profile = default_profile();
    merge_packs_with_profile(output, existing, containers, profile);
}

/// The default adapter's wave profile, or the translator's unknown-host default
/// (wave 0) when there is no adapter. A wave-0 pack matches neither a 32-lane
/// nor a 64-lane host, so the caller still warns instead of assuming one.
fn apply_default_profile() -> Option<HostWaves> {
    if let Some(profile) = caps_profile(std::env::var("RIPTIDE_PACK_CAPS").ok().as_deref()) {
        riptide_render::host::apply(profile);
        return Some(profile);
    }
    riptide_render::host::configure_default()
}

fn caps_profile(setting: Option<&str>) -> Option<HostWaves> {
    (setting == Some("warp")).then_some(HostWaves {
        vendor: 0x1414,
        max: 0,
    })
}

/// The default adapter's wave profile, or the translator's unknown-host default
/// (wave 0) when there is no adapter. A wave-0 pack matches neither a 32-lane
/// nor a 64-lane host, so the caller still warns instead of assuming one.
fn default_profile() -> HostWaves {
    if let Some(profile) = caps_profile(std::env::var("RIPTIDE_PACK_CAPS").ok().as_deref()) {
        eprintln!("NATIVE-PACK caps=warp profile vendor=0x1414 wave=0");
        return profile;
    }
    match apply_default_profile() {
        Some(profile) => profile,
        None => {
            eprintln!("NATIVE-PACK host unknown; translator keeps no host wave limit");
            HostWaves { vendor: 0, max: 0 }
        }
    }
}

#[cfg(test)]
mod caps_profile_tests {
    use super::caps_profile;

    #[test]
    fn warp_selects_wave_zero() {
        let profile = caps_profile(Some("warp")).expect("warp profile");
        assert_eq!(profile.vendor, 0x1414);
        assert_eq!(profile.max, 0);
        assert!(caps_profile(Some("nvidia")).is_none());
        assert!(caps_profile(None).is_none());
    }
}

/// Merge translated containers into an existing pack under `profile`. Every row
/// is keyed with this profile; the runtime derives its lookup key from its
/// adapter's profile, so a row keyed for another host is not found.
fn merge_packs_with_profile(
    output: PathBuf,
    existing: PathBuf,
    containers: Vec<String>,
    profile: HostWaves,
) {
    riptide_render::host::apply(profile);
    if let Err(error) = check_merge_source(&existing) {
        eprintln!("{error}");
        std::process::exit(2);
    }
    let mut builder = PackBuilder::default();
    let bytes = match std::fs::read(&existing) {
        Ok(bytes) => bytes,
        Err(error) => {
            eprintln!("NATIVE-PACK read {}: {error}", existing.display());
            std::process::exit(2);
        }
    };
    let mut reader = match riptide_pack::PackReader::open(bytes) {
        Ok(reader) => reader,
        Err(error) => {
            eprintln!("NATIVE-PACK open {}: {error}", existing.display());
            std::process::exit(2);
        }
    };
    let entries: Vec<_> = reader.entries().collect();
    for entry in entries {
        let blob = match reader.lookup(&entry.key) {
            Ok(blob) => blob.to_vec(),
            Err(error) => {
                eprintln!("NATIVE-PACK lookup {}: {error}", existing.display());
                std::process::exit(1);
            }
        };
        if let Err(error) = builder.insert(entry.key.hash, entry.key.stage, blob) {
            eprintln!("NATIVE-PACK insert: {error}");
            std::process::exit(1);
        }
    }
    let mut merged = 0;
    for input in containers {
        let input = PathBuf::from(input);
        let container = match std::fs::read(&input) {
            Ok(bytes) => bytes,
            Err(error) => {
                eprintln!("NATIVE-PACK read {}: {error}", input.display());
                std::process::exit(2);
            }
        };
        let host = match translate(&container) {
            Ok(host) => host,
            Err(error) => {
                eprintln!("NATIVE-PACK translate {}: {error}", input.display());
                std::process::exit(1);
            }
        };
        if let Err(diagnostics) = riptide_verify::verify_with_psv0(&host.dxil) {
            for diagnostic in diagnostics {
                eprintln!("NATIVE-PACK verify {diagnostic}");
            }
            std::process::exit(1);
        }
        let Some(stage) = native_pack_stage(host.stage) else {
            eprintln!("NATIVE-PACK unsupported stage {:?}", host.stage);
            std::process::exit(1);
        };
        let node_mask = key_node_mask(stage, 0);
        let flags = native_pack_flags(node_mask, 0);
        let blob = encode_host_shader(&host);
        let key = match native_pack_add_for_profile(
            &mut builder,
            profile,
            stage,
            &container,
            node_mask,
            0,
            blob,
        ) {
            Ok(key) => key,
            Err(PackError::DuplicateKey) => {
                println!(
                    "NATIVE-PACK merged stage={:?} duplicate skipped",
                    host.stage
                );
                continue;
            }
            Err(error) => {
                eprintln!("NATIVE-PACK add {}: {error}", input.display());
                std::process::exit(1);
            }
        };
        let key_hex: String = key.hash.iter().map(|byte| format!("{byte:02x}")).collect();
        log_key(stage, key, &flags);
        println!("NATIVE-PACK merged stage={:?} key={key_hex}", host.stage);
        merged += 1;
    }
    let (bytes, _) = match builder.build() {
        Ok(built) => built,
        Err(error) => {
            eprintln!("NATIVE-PACK build: {error}");
            std::process::exit(1);
        }
    };
    if let Err(error) = std::fs::write(&output, &bytes) {
        eprintln!("NATIVE-PACK write {}: {error}", output.display());
        std::process::exit(2);
    }
    if let Err(error) = write_fingerprint_sidecar(&output) {
        eprintln!("{error}");
        std::process::exit(2);
    }
    println!(
        "NATIVE-PACK merged entries={merged} pack={} path={}",
        bytes.len(),
        output.display()
    );
}

#[derive(Debug, PartialEq, Eq)]
struct ManifestRow {
    input: PathBuf,
    node_mask: u32,
    pso_flags: u32,
    expected: Option<String>,
    line: usize,
}

/// Parse one manifest line. `Ok(None)` is a blank line, a `#` comment or the
/// `container` header row. A data row that cannot be parsed is a named error
/// carrying its 1-based line number, so it cannot be skipped while the summary
/// still reports `failed=0`.
fn manifest_row(line: &str, line_number: usize) -> Result<Option<ManifestRow>, String> {
    let line = line.trim_end_matches(['\r', '\n']);
    // A UTF-8 BOM or leading whitespace before a comment or the header would
    // otherwise turn a valid Windows-authored manifest's first line into a
    // data row.
    let line = line.strip_prefix('\u{feff}').unwrap_or(line);
    let start = line.trim_start();
    if start.is_empty() || start.starts_with('#') {
        return Ok(None);
    }
    let labels: Vec<&str> = start.split('\t').collect();
    // The documented header is `container<TAB>node_mask<TAB>pso_flags
    // [<TAB>expected-key]`. Match its labels, not the `container` word alone:
    // a data row may legitimately name a file `container`.
    if labels.len() >= 3
        && labels[0] == "container"
        && labels[1] == "node_mask"
        && labels[2] == "pso_flags"
    {
        return Ok(None);
    }
    let fields: Vec<&str> = line.split('\t').collect();
    if fields.len() != 3 && fields.len() != 4 {
        return Err(format!(
            "manifest line {line_number}: expected 3 or 4 tab-separated columns, found {}",
            fields.len()
        ));
    }
    let node_mask = number(fields[1]).ok_or_else(|| {
        format!(
            "manifest line {line_number}: node mask {:?} is not a number",
            fields[1]
        )
    })?;
    let pso_flags = number(fields[2]).ok_or_else(|| {
        format!(
            "manifest line {line_number}: flags {:?} is not a number",
            fields[2]
        )
    })?;
    let expected = fields
        .get(3)
        .map(|value| (*value).to_owned())
        .filter(|value| !value.is_empty());
    Ok(Some(ManifestRow {
        input: PathBuf::from(fields[0]),
        node_mask,
        pso_flags,
        expected,
        line: line_number,
    }))
}

/// Parse the whole manifest before the merge touches the builder. A malformed
/// data row is a usage error, not a `RowResult`, so it is reported by name and
/// is not rescued by `--allow-partial`.
/// Print the pipeline key every manifest row would merge under, for the row's
/// node mask and for mask 1 (the runtime's graphics request).
fn keys(manifest: PathBuf) -> ExitCode {
    let profile = default_profile();
    riptide_render::host::apply(profile);
    let text = match std::fs::read_to_string(&manifest) {
        Ok(text) => text,
        Err(error) => {
            eprintln!("NATIVE-PACK read manifest {}: {error}", manifest.display());
            return ExitCode::from(2);
        }
    };
    let rows = match parse_manifest(&text) {
        Ok(rows) => rows,
        Err(error) => {
            eprintln!("NATIVE-PACK {error}");
            return ExitCode::from(1);
        }
    };
    for row in rows {
        let container = match std::fs::read(&row.input) {
            Ok(bytes) => bytes,
            Err(_) => continue,
        };
        let Some(stage) = riptide_pack::native_stage(&container) else {
            continue;
        };
        let mut masks = vec![row.node_mask];
        if !masks.contains(&1) {
            masks.push(1);
        }
        for mask in masks {
            let Some(key) =
                native_pack_key_for_profile(profile, stage, &container, mask, row.pso_flags)
            else {
                continue;
            };
            let hex: String = key.hash.iter().map(|byte| format!("{byte:02x}")).collect();
            println!(
                "{}\t{:?}\t{mask}\t{}\t{hex}",
                row.input.display(),
                stage,
                row.pso_flags
            );
        }
    }
    ExitCode::SUCCESS
}

fn parse_manifest(text: &str) -> Result<Vec<ManifestRow>, String> {
    let mut rows = Vec::new();
    for (index, line) in text.lines().enumerate() {
        if let Some(row) = manifest_row(line, index + 1)? {
            rows.push(row);
        }
    }
    Ok(rows)
}

#[derive(Debug, Default, PartialEq, Eq)]
struct MergeCounts {
    merged: u64,
    failed: u64,
    mismatch: u64,
    duplicate: u64,
}

impl MergeCounts {
    /// A failed or mismatched row makes the whole merge untrustworthy. A
    /// duplicate is the normal result of re-running a manifest over a pack
    /// that already holds the entry, so it does not close the merge.
    fn fail_closed(&self) -> bool {
        self.failed > 0 || self.mismatch > 0
    }

    fn record(&mut self, result: RowResult) {
        match result {
            RowResult::Merged => self.merged += 1,
            RowResult::Failed => self.failed += 1,
            RowResult::Mismatch => self.mismatch += 1,
            RowResult::Duplicate => self.duplicate += 1,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum RowResult {
    Merged,
    Failed,
    Mismatch,
    Duplicate,
}

fn merge_exit(counts: &MergeCounts, allow_partial: bool) -> ExitCode {
    if counts.fail_closed() && !allow_partial {
        ExitCode::from(1)
    } else {
        ExitCode::SUCCESS
    }
}

type TranslateRow<'a> = &'a (dyn Fn(&[u8]) -> Result<HostShader, String> + Sync);
type VerifyRow<'a> = &'a (dyn Fn(&[u8]) -> Result<(), Vec<String>> + Sync);

/// A row the parallel pass finished translating and keying: everything the
/// serial pass needs to insert it, in manifest order. Holding the container is
/// what lets the serial pass insert under the same key the parallel pass
/// checked, without re-reading or re-translating the row.
struct PreparedRow {
    input: PathBuf,
    line: usize,
    container: Vec<u8>,
    stage: Stage,
    node_mask: u32,
    pso_flags: u32,
    blob: Vec<u8>,
}

/// A row's result after the work that may run on any thread. `Rejected` keeps
/// its stderr lines rather than printing them, so a parallel merge emits them
/// in manifest order exactly as the serial loop did.
enum RowOutcome {
    Ready(PreparedRow),
    Rejected {
        result: RowResult,
        messages: Vec<String>,
    },
}

fn rejected(result: RowResult, messages: Vec<String>) -> RowOutcome {
    RowOutcome::Rejected { result, messages }
}

/// Translate, verify and key one manifest row without touching the builder.
///
/// This is the only per-row work that runs in parallel. The profile is applied
/// before translation: the translator's wave cap changes the emitted DXIL as
/// well as the key, so the blob and the key must be produced under the same
/// host profile even if the caller forgets to.
#[allow(clippy::too_many_arguments)]
fn prepare_manifest_row(
    input: &Path,
    node_mask: u32,
    pso_flags: u32,
    expected: Option<&str>,
    line: usize,
    profile: HostWaves,
    translate_row: TranslateRow<'_>,
    verify_row: VerifyRow<'_>,
) -> RowOutcome {
    riptide_render::host::apply(profile);
    let container = match std::fs::read(input) {
        Ok(bytes) => bytes,
        Err(error) => {
            return rejected(
                RowResult::Failed,
                vec![format!(
                    "NATIVE-PACK manifest read {} line {}: {error}",
                    input.display(),
                    line
                )],
            );
        }
    };
    let host = match translate_row(&container) {
        Ok(host) => host,
        Err(error) => {
            return rejected(
                RowResult::Failed,
                vec![format!(
                    "NATIVE-PACK manifest translate {} line {}: {error}",
                    input.display(),
                    line
                )],
            );
        }
    };
    if let Err(diagnostics) = verify_row(&host.dxil) {
        return rejected(
            RowResult::Failed,
            diagnostics
                .into_iter()
                .map(|diagnostic| {
                    format!(
                        "NATIVE-PACK manifest verify {} line {}: {diagnostic}",
                        input.display(),
                        line
                    )
                })
                .collect(),
        );
    }
    let Some(stage) = native_pack_stage(host.stage) else {
        return rejected(
            RowResult::Failed,
            vec![format!(
                "NATIVE-PACK manifest unsupported stage {:?}",
                host.stage
            )],
        );
    };
    let node_mask = key_node_mask(stage, node_mask);
    let Some(key) =
        native_pack_key_for_profile(profile, host.stage, &container, node_mask, pso_flags)
    else {
        return rejected(
            RowResult::Failed,
            vec![format!(
                "NATIVE-PACK manifest unsupported stage {:?}",
                host.stage
            )],
        );
    };
    let key_hex: String = key.hash.iter().map(|byte| format!("{byte:02x}")).collect();
    if let Some(expected) = expected
        && expected != key_hex
    {
        return rejected(
            RowResult::Mismatch,
            vec![format!(
                "NATIVE-PACK manifest key mismatch {} line {} expected={expected} computed={key_hex}",
                input.display(),
                line
            )],
        );
    }
    RowOutcome::Ready(PreparedRow {
        input: input.to_owned(),
        line,
        container,
        stage,
        node_mask,
        pso_flags,
        blob: encode_host_shader(&host),
    })
}

/// Insert one prepared row and print its messages. Rows reach this in manifest
/// order, so duplicate accounting and entry content match the serial merge
/// byte for byte.
fn commit_manifest_row(
    builder: &mut PackBuilder,
    profile: HostWaves,
    outcome: RowOutcome,
    emit: &mut dyn FnMut(&str),
) -> RowResult {
    match outcome {
        RowOutcome::Ready(row) => match native_pack_add_for_profile(
            builder,
            profile,
            row.stage,
            &row.container,
            row.node_mask,
            row.pso_flags,
            row.blob,
        ) {
            Ok(_) => RowResult::Merged,
            Err(PackError::DuplicateKey) => RowResult::Duplicate,
            Err(error) => {
                emit(&format!(
                    "NATIVE-PACK manifest add {} line {}: {error}",
                    row.input.display(),
                    row.line
                ));
                RowResult::Failed
            }
        },
        RowOutcome::Rejected { result, messages } => {
            for message in messages {
                emit(&message);
            }
            result
        }
    }
}

/// Translate rows on `threads` cores in bounded chunks, then insert them in
/// manifest order on this thread. A chunk is joined before its results are
/// consumed, so the memory held is at most one chunk of translated rows, not
/// the whole 100k-row manifest.
#[allow(clippy::too_many_arguments)]
fn merge_manifest_rows(
    builder: &mut PackBuilder,
    rows: &[ManifestRow],
    profile: HostWaves,
    threads: usize,
    translate_row: TranslateRow<'_>,
    verify_row: VerifyRow<'_>,
    emit: &mut dyn FnMut(&str),
) -> MergeCounts {
    let threads = threads.max(1);
    let pool = match rayon::ThreadPoolBuilder::new().num_threads(threads).build() {
        Ok(pool) => pool,
        Err(error) => {
            emit(&format!("NATIVE-PACK thread pool: {error}"));
            let mut counts = MergeCounts::default();
            for row in rows {
                let outcome = prepare_manifest_row(
                    &row.input,
                    row.node_mask,
                    row.pso_flags,
                    row.expected.as_deref(),
                    row.line,
                    profile,
                    translate_row,
                    verify_row,
                );
                counts.record(commit_manifest_row(builder, profile, outcome, emit));
            }
            return counts;
        }
    };
    let chunk_rows = threads.saturating_mul(8).clamp(8, 256);
    let mut counts = MergeCounts::default();
    use rayon::prelude::*;
    for chunk in rows.chunks(chunk_rows) {
        let outcomes: Vec<RowOutcome> = pool.install(|| {
            chunk
                .par_iter()
                .map(|row| {
                    prepare_manifest_row(
                        &row.input,
                        row.node_mask,
                        row.pso_flags,
                        row.expected.as_deref(),
                        row.line,
                        profile,
                        translate_row,
                        verify_row,
                    )
                })
                .collect()
        });
        for outcome in outcomes {
            counts.record(commit_manifest_row(builder, profile, outcome, emit));
        }
    }
    counts
}

/// The thread count a manifest merge uses: all cores, or `RIPTIDE_PACK_THREADS`
/// when it names a positive number.
fn merge_manifest_threads() -> usize {
    if let Ok(value) = std::env::var("RIPTIDE_PACK_THREADS")
        && let Ok(threads) = value.trim().parse::<usize>()
        && threads > 0
    {
        return threads;
    }
    std::thread::available_parallelism()
        .map(|threads| threads.get())
        .unwrap_or(1)
}

/// Merge a per-container manifest. Each row carries its own node mask and PSO
/// flags, because the pack key includes both; a single (0, 0) default would
/// miss the node-mask-1 compute PSOs. The expected key column is checked
/// before insertion, so a mismatched translation is counted, not packed.
///
/// A failed or mismatched row closes the merge by default: the summary still
/// names the counters, but the output pack is not written and the exit status
/// is nonzero. `--allow-partial` writes it and exits 0 for historical
/// reproduction. A row that cannot be parsed is a named error with its 1-based
/// line number and closes the merge regardless of `--allow-partial`.
fn merge_manifest(
    output: PathBuf,
    existing: PathBuf,
    manifest: PathBuf,
    allow_partial: bool,
) -> ExitCode {
    // The translated entries join the pack key with the host's wave limit, and
    // the runtime derives the same limit from its adapter, so the offline pack
    // must be built for the host it will run on (as `merge_packs` and
    // `single_pack` already do).
    let profile = default_profile();
    merge_manifest_with_profile(output, existing, manifest, allow_partial, profile)
}

/// Merge a per-container manifest under `profile`. Each row's key includes the
/// profile, so the pack is only found by a runtime configured with the same
/// adapter profile.
fn merge_manifest_with_profile(
    output: PathBuf,
    existing: PathBuf,
    manifest: PathBuf,
    allow_partial: bool,
    profile: HostWaves,
) -> ExitCode {
    riptide_render::host::apply(profile);
    if let Err(error) = check_merge_source(&existing) {
        eprintln!("{error}");
        std::process::exit(2);
    }
    let mut builder = PackBuilder::default();
    let existing_bytes = match std::fs::read(&existing) {
        Ok(bytes) => bytes,
        Err(error) => {
            eprintln!("NATIVE-PACK read {}: {error}", existing.display());
            std::process::exit(2);
        }
    };
    let mut reader = match riptide_pack::PackReader::open(existing_bytes) {
        Ok(reader) => reader,
        Err(error) => {
            eprintln!("NATIVE-PACK open {}: {error}", existing.display());
            std::process::exit(2);
        }
    };
    let entries: Vec<_> = reader.entries().collect();
    for entry in entries {
        let blob = match reader.lookup(&entry.key) {
            Ok(blob) => blob.to_vec(),
            Err(error) => {
                eprintln!("NATIVE-PACK lookup {}: {error}", existing.display());
                std::process::exit(1);
            }
        };
        if let Err(error) = builder.insert(entry.key.hash, entry.key.stage, blob) {
            eprintln!("NATIVE-PACK insert: {error}");
            std::process::exit(1);
        }
    }
    let text = match std::fs::read_to_string(&manifest) {
        Ok(text) => text,
        Err(error) => {
            eprintln!("NATIVE-PACK read manifest {}: {error}", manifest.display());
            std::process::exit(2);
        }
    };
    // Parse every row before the merge loop: a malformed row is a named usage
    // error and no pack is written, whether or not `--allow-partial` is set.
    let rows = match parse_manifest(&text) {
        Ok(rows) => rows,
        Err(error) => {
            eprintln!("NATIVE-PACK {error}");
            return ExitCode::from(1);
        }
    };
    let translate_row = |container: &[u8]| translate(container).map_err(|error| error.to_string());
    let verify_row = |dxil: &[u8]| -> Result<(), Vec<String>> {
        riptide_verify::verify_with_psv0(dxil)
            .map(|_| ())
            .map_err(|diagnostics| {
                diagnostics
                    .into_iter()
                    .map(|diagnostic| diagnostic.to_string())
                    .collect()
            })
    };
    let threads = merge_manifest_threads();
    let counts = merge_manifest_rows(
        &mut builder,
        &rows,
        profile,
        threads,
        &translate_row,
        &verify_row,
        &mut |message| eprintln!("{message}"),
    );
    let (bytes, _) = match builder.build() {
        Ok(built) => built,
        Err(error) => {
            eprintln!("NATIVE-PACK manifest build: {error}");
            std::process::exit(1);
        }
    };
    println!(
        "NATIVE-PACK manifest merged={} failed={} mismatch={} duplicate={} pack={} path={}",
        counts.merged,
        counts.failed,
        counts.mismatch,
        counts.duplicate,
        bytes.len(),
        output.display()
    );
    let exit = merge_exit(&counts, allow_partial);
    if exit != ExitCode::SUCCESS {
        eprintln!(
            "NATIVE-PACK manifest not written: failed={} mismatch={}; pass --allow-partial to reproduce the partial pack",
            counts.failed, counts.mismatch
        );
        return exit;
    }
    if let Err(error) = std::fs::write(&output, &bytes) {
        eprintln!("NATIVE-PACK write {}: {error}", output.display());
        std::process::exit(2);
    }
    if let Err(error) = write_fingerprint_sidecar(&output) {
        eprintln!("{error}");
        std::process::exit(2);
    }
    ExitCode::SUCCESS
}

fn single_pack(input: PathBuf, output: PathBuf, node_mask: u32, pso_flags: u32) {
    if apply_default_profile().is_none() {
        eprintln!("NATIVE-PACK host unknown; translator keeps no host wave limit");
    }
    let container = match std::fs::read(&input) {
        Ok(bytes) => bytes,
        Err(error) => {
            eprintln!("NATIVE-PACK read {}: {error}", input.display());
            std::process::exit(2);
        }
    };
    let host = match translate(&container) {
        Ok(host) => host,
        Err(error) => {
            eprintln!("NATIVE-PACK translate {}: {error}", input.display());
            std::process::exit(1);
        }
    };
    if let Err(diagnostics) = riptide_verify::verify_with_psv0(&host.dxil) {
        for diagnostic in diagnostics {
            eprintln!("NATIVE-PACK verify {diagnostic}");
        }
        std::process::exit(1);
    }
    let Some(stage) = native_pack_stage(host.stage) else {
        eprintln!("NATIVE-PACK unsupported stage {:?}", host.stage);
        std::process::exit(1);
    };
    let flags = native_pack_flags(key_node_mask(stage, node_mask), pso_flags);
    let blob = encode_host_shader(&host);
    let mut builder = PackBuilder::default();
    let key = match builder.add(stage, &container, &flags, blob) {
        Ok(key) => key,
        Err(error) => {
            eprintln!("NATIVE-PACK add: {error}");
            std::process::exit(1);
        }
    };
    let (bytes, _) = match builder.build() {
        Ok(built) => built,
        Err(error) => {
            eprintln!("NATIVE-PACK build: {error}");
            std::process::exit(1);
        }
    };
    if let Err(error) = std::fs::write(&output, &bytes) {
        eprintln!("NATIVE-PACK write {}: {error}", output.display());
        std::process::exit(2);
    }
    if let Err(error) = write_fingerprint_sidecar(&output) {
        eprintln!("{error}");
        std::process::exit(2);
    }
    let key_hex: String = key.hash.iter().map(|byte| format!("{byte:02x}")).collect();
    log_key(stage, key, &flags);
    println!(
        "NATIVE-PACK ok stage={:?} entries=1 key={key_hex} dxil={} pack={} path={}",
        host.stage,
        host.dxil.len(),
        bytes.len(),
        output.display()
    );
}

#[cfg(test)]
mod tests {
    use super::{
        Command, ExitCode, FINGERPRINT_TAIL, HostShader, ManifestRow, MergeCounts, PackBuilder,
        PackLine, ProfileLine, RowResult, commit_manifest_row, env_line, escape_switch,
        fingerprint_parts, first_pack_key, merge_exit, merge_manifest_rows, parse_args,
        parse_key_args, parse_manifest, prepare_manifest_row, profile_line, run,
    };

    fn args(values: &[&str]) -> Vec<String> {
        values.iter().map(|value| (*value).to_owned()).collect()
    }

    fn fake_host() -> HostShader {
        HostShader {
            stage: riptide_shader::HwStage::Cs,
            dxil: Vec::new(),
            user_data: Vec::new(),
            samplers: Vec::new(),
            static_samplers: Vec::new(),
            root_cbvs: Vec::new(),
            root_srvs: Vec::new(),
            root_uavs: Vec::new(),
            root_indexed_views: Vec::new(),
            buffer_kinds: Vec::new(),
        }
    }

    /// The translator's host wave is process-wide. Tests that read or set it
    /// hold this lock; the guard restores the previous wave even on a panic.
    static HOST: std::sync::Mutex<()> = std::sync::Mutex::new(());

    struct HostGuard {
        _guard: std::sync::MutexGuard<'static, ()>,
        previous: u32,
    }

    impl HostGuard {
        fn new() -> Self {
            let guard = HOST.lock().unwrap_or_else(|error| error.into_inner());
            let previous = riptide_shader::emit::host_settings()[0];
            Self {
                _guard: guard,
                previous,
            }
        }
    }

    impl Drop for HostGuard {
        fn drop(&mut self) {
            riptide_shader::emit::set_host_max_wave(self.previous);
        }
    }

    fn amd_profile() -> riptide_render::host::HostWaves {
        riptide_render::host::waves_for_vendor(riptide_render::host::VENDOR_AMD)
    }

    #[test]
    fn the_env_line_names_only_the_set_switches() {
        let switches = vec![
            (
                "VICTORY_VIEW_HEAP_LIMIT".to_owned(),
                Some("999999".to_owned()),
            ),
            ("VICTORY_BVH_BOUNDS".to_owned(), None),
        ];
        assert_eq!(
            env_line(&switches),
            "NATIVE-PACK env switches=VICTORY_VIEW_HEAP_LIMIT=999999"
        );
        assert_eq!(env_line(&[]), "NATIVE-PACK env switches=(none)");
    }

    #[test]
    fn single_entry_keeps_both_paths() {
        assert_eq!(
            parse_args(args(&["input.xsc", "output.hsh"]).into_iter()),
            Ok(Command::Single {
                input: "input.xsc".into(),
                output: "output.hsh".into(),
                node_mask: 0,
                pso_flags: 0,
            })
        );
    }

    #[test]
    fn single_entry_keeps_paths_with_optional_key_arguments() {
        for (tail, pso_flags) in [(&["0x7"][..], 0), (&["0x7", "19"][..], 19)] {
            let values = ["input.xsc", "output.hsh"]
                .into_iter()
                .chain(tail.iter().copied());
            assert_eq!(
                parse_args(values.map(str::to_owned)),
                Ok(Command::Single {
                    input: "input.xsc".into(),
                    output: "output.hsh".into(),
                    node_mask: 7,
                    pso_flags,
                })
            );
        }
    }

    #[test]
    fn merge_flag_selects_merge() {
        assert_eq!(
            parse_args(args(&["--merge", "output.hsh", "existing.hsh", "input.xsc"]).into_iter()),
            Ok(Command::Merge {
                output: "output.hsh".into(),
                existing: "existing.hsh".into(),
                containers: args(&["input.xsc"]),
            })
        );
    }

    #[test]
    fn merge_manifest_flag_selects_manifest() {
        assert_eq!(
            parse_args(
                args(&[
                    "--merge-manifest",
                    "output.hsh",
                    "existing.hsh",
                    "manifest.tsv"
                ])
                .into_iter()
            ),
            Ok(Command::MergeManifest {
                output: "output.hsh".into(),
                existing: "existing.hsh".into(),
                manifest: "manifest.tsv".into(),
                allow_partial: false,
            })
        );
    }

    #[test]
    fn merge_manifest_opt_out_flag_is_parsed() {
        assert_eq!(
            parse_args(
                args(&[
                    "--merge-manifest",
                    "--allow-partial",
                    "output.hsh",
                    "existing.hsh",
                    "manifest.tsv"
                ])
                .into_iter()
            ),
            Ok(Command::MergeManifest {
                output: "output.hsh".into(),
                existing: "existing.hsh".into(),
                manifest: "manifest.tsv".into(),
                allow_partial: true,
            })
        );
    }

    #[test]
    fn a_compute_manifest_row_is_stored_under_the_console_node_mask() {
        use riptide_pack::{PackBuilder, PackReader, Stage};

        let _host = HostGuard::new();

        let container = b"compute container";
        let stage = super::native_pack_stage(riptide_shader::HwStage::Cs).unwrap();
        assert_eq!(stage, Stage::Cs);
        // A manifest row that says node 0 selects the single-GPU console mask.
        let mask = super::key_node_mask(stage, 0);
        assert_eq!(mask, 1);
        let flags = riptide_render::roots::native_pack_flags(mask, 0);
        let mut builder = PackBuilder::default();
        let key = builder
            .add(stage, container, &flags, vec![1, 2, 3])
            .unwrap();
        let (bytes, _) = builder.build().unwrap();
        let mut pack = PackReader::open(bytes).unwrap();
        assert!(pack.lookup(&key).is_ok());
        // The runtime derives the same key for a compute container at mask 1.
        let runtime =
            riptide_render::roots::native_pack_key(riptide_shader::HwStage::Cs, container, 1, 0)
                .unwrap();
        assert_eq!(runtime, key);
        // Graphics keep mask 0.
        assert_eq!(super::key_node_mask(Stage::Vs, 0), 0);
    }

    #[test]
    fn malformed_arguments_exit_with_status_two() {
        for values in [
            &["input.xsc"][..],
            &["input.xsc", "output.hsh", "nope"],
            &["input.xsc", "output.hsh", "1", "2", "3"],
            &["--merge", "output.hsh"],
            &["--merge-manifest", "output.hsh"],
            &["--merge-manifest", "--allow-partial", "output.hsh"],
            &[
                "--merge-manifest",
                "output.hsh",
                "existing.hsh",
                "manifest.tsv",
                "extra",
            ],
        ] {
            assert!(parse_args(args(values).into_iter()).is_err());
            assert_eq!(run(args(values).into_iter()), ExitCode::from(2));
        }
    }

    #[test]
    fn help_exits_zero() {
        assert_eq!(run(args(&["--help"]).into_iter()), ExitCode::SUCCESS);
        assert_eq!(run(args(&["-h"]).into_iter()), ExitCode::SUCCESS);
    }

    #[test]
    fn merge_gate_closes_on_failures_and_mismatches() {
        let failed = MergeCounts {
            failed: 1,
            ..MergeCounts::default()
        };
        assert_eq!(merge_exit(&failed, false), ExitCode::from(1));
        assert_eq!(merge_exit(&failed, true), ExitCode::SUCCESS);

        let mismatch = MergeCounts {
            mismatch: 1,
            ..MergeCounts::default()
        };
        assert_eq!(merge_exit(&mismatch, false), ExitCode::from(1));
        assert_eq!(merge_exit(&mismatch, true), ExitCode::SUCCESS);

        let duplicate = MergeCounts {
            duplicate: 1,
            ..MergeCounts::default()
        };
        assert_eq!(merge_exit(&duplicate, false), ExitCode::SUCCESS);
        assert_eq!(
            merge_exit(
                &MergeCounts {
                    merged: 1,
                    ..MergeCounts::default()
                },
                false
            ),
            ExitCode::SUCCESS
        );
    }

    #[test]
    fn verifier_failure_row_is_counted_and_closes_the_merge() {
        let _host = HostGuard::new();
        let dir = std::env::temp_dir().join(format!("native-pack-unit-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let input = dir.join("row.xsc");
        std::fs::write(&input, b"synthetic").unwrap();

        let mut builder = PackBuilder::default();
        let translate_row = |_container: &[u8]| Ok::<_, String>(fake_host());
        let verify_row =
            |_dxil: &[u8]| -> Result<(), Vec<String>> { Err(vec!["bad record".to_owned()]) };
        let profile = riptide_render::host::waves_for_vendor(riptide_render::host::VENDOR_NVIDIA);
        let outcome =
            prepare_manifest_row(&input, 0, 0, None, 1, profile, &translate_row, &verify_row);
        let mut printed = Vec::new();
        let result = commit_manifest_row(&mut builder, profile, outcome, &mut |message| {
            printed.push(message.to_owned());
        });
        assert_eq!(result, RowResult::Failed);
        assert!(printed.iter().any(|line| line.contains("bad record")));

        let mut counts = MergeCounts::default();
        counts.record(result);
        assert_eq!(counts.failed, 1);
        assert_eq!(merge_exit(&counts, false), ExitCode::from(1));
        assert_eq!(merge_exit(&counts, true), ExitCode::SUCCESS);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn a_manifest_row_translates_and_keys_under_its_profile() {
        let _host = HostGuard::new();
        let profile = amd_profile();
        riptide_shader::emit::set_host_max_wave(0);

        let dir = std::env::temp_dir().join(format!(
            "native-pack-manifest-profile-{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let input = dir.join("row.xsc");
        let container = b"synthetic profile row";
        std::fs::write(&input, container).unwrap();

        let mut builder = PackBuilder::default();
        let translated_wave = std::sync::atomic::AtomicU32::new(u32::MAX);
        let translate_row = |_container: &[u8]| -> Result<HostShader, String> {
            translated_wave.store(
                riptide_shader::emit::host_settings()[0],
                std::sync::atomic::Ordering::Relaxed,
            );
            Ok(fake_host())
        };
        let verify_row = |_dxil: &[u8]| -> Result<(), Vec<String>> { Ok(()) };
        let outcome =
            prepare_manifest_row(&input, 0, 0, None, 1, profile, &translate_row, &verify_row);
        let result = commit_manifest_row(&mut builder, profile, outcome, &mut |_| {});

        assert_eq!(result, RowResult::Merged);
        assert_eq!(
            translated_wave.load(std::sync::atomic::Ordering::Relaxed),
            64,
            "prepare_manifest_row translated before it applied the AMD profile"
        );

        let (bytes, _) = builder.build().unwrap();
        let mut pack = riptide_pack::PackReader::open(bytes).unwrap();
        let node_mask = super::key_node_mask(riptide_pack::Stage::Cs, 0);
        let amd_key = riptide_render::roots::native_pack_key_for_profile(
            profile,
            riptide_shader::HwStage::Cs,
            container,
            node_mask,
            0,
        )
        .unwrap();
        assert!(pack.lookup(&amd_key).is_ok());
        for other in [
            riptide_render::host::waves_for_vendor(riptide_render::host::VENDOR_NVIDIA),
            riptide_render::host::HostWaves { vendor: 0, max: 0 },
        ] {
            let other_key = riptide_render::roots::native_pack_key_for_profile(
                other,
                riptide_shader::HwStage::Cs,
                container,
                node_mask,
                0,
            )
            .unwrap();
            assert!(
                pack.lookup(&other_key).is_err(),
                "the AMD row was found under wave {}",
                other.max
            );
        }
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn key_arguments_default_to_zero() {
        assert_eq!(parse_key_args(&[]), Ok((0, 0)));
        assert_eq!(parse_key_args(&args(&["7"])), Ok((7, 0)));
    }

    #[test]
    fn decimal_and_hex_key_arguments_are_equal() {
        assert_eq!(parse_key_args(&args(&["19", "0x13"])), Ok((19, 19)));
    }

    #[test]
    fn malformed_key_argument_is_rejected() {
        assert!(parse_key_args(&args(&["nope"])).is_err());
        assert!(parse_key_args(&args(&["4294967296"])).is_err());
    }

    #[test]
    fn extra_key_arguments_are_rejected() {
        assert!(parse_key_args(&args(&["1", "2", "3"])).is_err());
    }

    #[test]
    fn help_is_a_command() {
        for values in [
            &["--help"][..],
            &["-h"][..],
            &["--fingerprint", "--help"][..],
        ] {
            assert_eq!(parse_args(args(values).into_iter()), Ok(Command::Help));
        }
        assert!(super::HELP.contains("--fingerprint"));
        assert_eq!(run(args(&["--help"]).into_iter()), ExitCode::SUCCESS);
    }

    #[test]
    fn fingerprint_selects_the_profile_command() {
        assert_eq!(
            parse_args(args(&["--fingerprint"]).into_iter()),
            Ok(Command::Fingerprint {
                pack: None,
                source: None,
                node_mask: 0,
                pso_flags: 0,
            })
        );
        assert_eq!(
            parse_args(args(&["--fingerprint", "pack.hsh"]).into_iter()),
            Ok(Command::Fingerprint {
                pack: Some("pack.hsh".into()),
                source: None,
                node_mask: 0,
                pso_flags: 0,
            })
        );
        assert_eq!(
            parse_args(args(&["--fingerprint", "pack.hsh", "input.xsc", "7", "0x13"]).into_iter()),
            Ok(Command::Fingerprint {
                pack: Some("pack.hsh".into()),
                source: Some("input.xsc".into()),
                node_mask: 7,
                pso_flags: 19,
            })
        );
    }

    #[test]
    fn malformed_fingerprint_arguments_exit_with_status_two() {
        for values in [
            &["--fingerprint", "pack.hsh", "input.xsc", "1", "2", "3"][..],
            &["--fingerprint", "pack.hsh", "input.xsc", "nope"][..],
        ] {
            assert!(parse_args(args(values).into_iter()).is_err());
            assert_eq!(run(args(values).into_iter()), ExitCode::from(2));
        }
    }

    #[test]
    fn fingerprint_parts_reads_the_source_flags_and_switches() {
        let mut fingerprint = b"0123456789abcdef".to_vec();
        fingerprint.push(0);
        fingerprint.push(1);
        fingerprint.extend_from_slice(b"VICTORY_A=1\0VICTORY_B=\0");
        fingerprint.extend_from_slice(&[0; FINGERPRINT_TAIL]);
        let (source, debug_assertions, diagnostics, switches) = fingerprint_parts(&fingerprint);
        assert_eq!(source, "0123456789abcdef");
        assert!(debug_assertions);
        assert!(!diagnostics);
        assert_eq!(
            switches,
            vec![
                ("VICTORY_A".to_owned(), Some("1".to_owned())),
                ("VICTORY_B".to_owned(), None),
            ]
        );
    }

    #[test]
    fn fingerprint_parts_matches_the_real_fingerprint_layout() {
        let _host = HostGuard::new();
        let fingerprint = riptide_shader::emit::translation_fingerprint();
        let (source, _debug_assertions, _diagnostics, switches) = fingerprint_parts(&fingerprint);
        assert_eq!(source.len(), 32);
        assert!(source.chars().all(|c| c.is_ascii_hexdigit()));
        assert!(!switches.is_empty());
        assert!(
            switches
                .iter()
                .all(|(name, _)| name.starts_with("VICTORY_"))
        );
        assert!(
            switches
                .iter()
                .any(|(name, _)| name == "VICTORY_GROUP_SYNC")
        );

        let host = riptide_shader::emit::host_settings();
        let tail = &fingerprint[fingerprint.len() - FINGERPRINT_TAIL..];
        let word = |offset: usize| {
            u32::from_le_bytes(
                tail[offset..offset + 4]
                    .try_into()
                    .expect("fixed word width"),
            )
        };
        assert_eq!(word(0), host[0]);
        assert_eq!(word(4), host[3]);
        assert_eq!(word(8), host[1]);
        assert_eq!(word(12), host[2]);
        assert_eq!(word(16), riptide_shader::emit::loop_limit());
        assert_eq!(tail[20], riptide_shader::emit::group_sync());
        assert_eq!(word(21), riptide_shader::emit::shader_opt());
    }

    #[test]
    fn profile_line_maps_every_host_field() {
        let _host = HostGuard::new();
        let fingerprint = riptide_shader::emit::translation_fingerprint();
        let profile = profile_line(&fingerprint);
        let host = riptide_shader::emit::host_settings();
        assert_eq!(profile.source_prefix.len(), 16);
        assert_eq!(profile.wave, host[0]);
        assert_eq!(profile.heap, host[1]);
        assert_eq!(profile.raw, host[2]);
        assert_eq!(profile.rdna, host[3]);
        assert_eq!(profile.loops, riptide_shader::emit::loop_limit());
        assert_eq!(profile.opt, riptide_shader::emit::shader_opt());
        assert_eq!(profile.group_sync, riptide_shader::emit::group_sync());
        assert_eq!(profile.hex.len(), 32);
        assert_eq!(profile.fingerprint_len, fingerprint.len());
    }

    #[test]
    fn first_pack_key_reads_only_the_first_entry() {
        let _host = HostGuard::new();
        let path =
            std::env::temp_dir().join(format!("native-pack-first-key-{}.hsh", std::process::id()));
        let (empty, _) = riptide_pack::PackBuilder::default().build().unwrap();
        std::fs::write(&path, empty).unwrap();
        assert_eq!(first_pack_key(&path), Ok(None));

        let mut builder = riptide_pack::PackBuilder::default();
        let key = builder
            .add(
                riptide_pack::Stage::Cs,
                b"source",
                &default_flags(),
                vec![0xa5],
            )
            .unwrap();
        let (bytes, _) = builder.build().unwrap();
        std::fs::write(&path, bytes).unwrap();
        assert_eq!(first_pack_key(&path), Ok(Some(key)));
        let _ = std::fs::remove_file(path);
    }

    fn default_flags() -> Vec<u8> {
        riptide_render::roots::native_pack_flags(0, 0)
    }

    #[test]
    fn a_fixed_profile_formats_the_exact_fingerprint_line() {
        let profile = ProfileLine {
            source_prefix: "0123456789abcdef".into(),
            switches: vec![
                ("VICTORY_GROUP_SYNC".into(), Some("2".into())),
                ("VICTORY_SHADER_OPT".into(), None),
            ],
            wave: 32,
            rdna: 0,
            heap: 1_048_576,
            raw: 0,
            loops: 1_048_576,
            opt: 63,
            group_sync: 2,
            debug_assertions: false,
            diagnostics: false,
            hex: "30313233343536373839616263646566".into(),
            fingerprint_len: 16,
        };
        assert_eq!(
            profile.render(),
            "NATIVE-PACK fingerprint source=0123456789abcdef debug_assertions=false \
             diagnostics=false switches=VICTORY_GROUP_SYNC=2,VICTORY_SHADER_OPT=<unset> \
             wave=32 rdna=0 heap=1048576 raw=0 loop=1048576 opt=63 group_sync=2 \
             hex=30313233343536373839616263646566 fp_len=16"
        );
    }

    #[test]
    fn switch_values_stay_on_one_line() {
        assert_eq!(escape_switch("plain-1"), "plain-1");
        assert_eq!(escape_switch("a b,c\\d\n"), "a\\x20b\\,c\\\\d\\n");
    }

    #[test]
    fn merge_writes_the_fingerprint_sidecar() {
        let _host = HostGuard::new();
        let dir =
            std::env::temp_dir().join(format!("native-pack-merge-sidecar-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let existing = dir.join("existing.hsh");
        let output = dir.join("merged.hsh");
        let (empty, _) = riptide_pack::PackBuilder::default().build().unwrap();
        std::fs::write(&existing, empty).unwrap();
        // The CLI configures the host before it derives the fingerprint.
        super::apply_default_profile();
        std::fs::write(
            super::fingerprint_path(&existing),
            format!(
                "{}\n",
                super::hex(&riptide_shader::emit::translation_fingerprint())
            ),
        )
        .unwrap();

        super::merge_packs(output.clone(), existing, Vec::new());

        assert!(output.exists());
        let sidecar = super::fingerprint_path(&output);
        assert_eq!(
            std::fs::read_to_string(&sidecar).unwrap(),
            format!(
                "{}\n",
                super::hex(&riptide_shader::emit::translation_fingerprint())
            )
        );
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn merge_entries_write_the_sidecar_for_the_profile_they_are_given() {
        let _host = HostGuard::new();
        let profile = amd_profile();
        assert_eq!(profile.max, 64);
        riptide_render::host::apply(profile);
        let expected = format!(
            "{}\n",
            super::hex(&riptide_shader::emit::translation_fingerprint())
        );

        let dir = merge_dir("profile-sidecar");
        let existing = existing_empty_pack(&dir);
        std::fs::write(super::fingerprint_path(&existing), &expected).unwrap();

        // The wave-0 state the old merge inherited; the merge must apply the
        // profile it is given instead.
        riptide_shader::emit::set_host_max_wave(0);
        let output = dir.join("merged.hsh");
        super::merge_packs_with_profile(output.clone(), existing.clone(), Vec::new(), profile);
        assert_eq!(
            std::fs::read_to_string(super::fingerprint_path(&output)).unwrap(),
            expected,
            "merge_packs_with_profile did not write the AMD sidecar"
        );

        riptide_shader::emit::set_host_max_wave(0);
        let manifest = dir.join("manifest.tsv");
        std::fs::write(&manifest, "container\tnode_mask\tpso_flags\texpected-key\n").unwrap();
        let output = dir.join("merged-manifest.hsh");
        let exit =
            super::merge_manifest_with_profile(output.clone(), existing, manifest, false, profile);
        assert_eq!(exit, ExitCode::SUCCESS);
        assert_eq!(
            std::fs::read_to_string(super::fingerprint_path(&output)).unwrap(),
            expected,
            "merge_manifest_with_profile did not write the AMD sidecar"
        );
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn merge_manifest_output_aliasing_a_row_container_is_rejected() {
        let dir = merge_dir("manifest-alias");
        let output = dir.join("input.xsc");
        let existing = dir.join("existing.hsh");
        let manifest = dir.join("manifest.tsv");
        std::fs::write(&output, b"container").unwrap();
        std::fs::write(&existing, b"existing-pack").unwrap();
        let rows = format!("{}\t0\t0\n", output.display());
        std::fs::write(&manifest, &rows).unwrap();
        let manifest_path = manifest.clone();
        let command = Command::MergeManifest {
            output: output.clone(),
            existing,
            manifest,
            allow_partial: false,
        };

        let error = super::reject_aliases(&command).unwrap_err();

        assert!(error.contains("resolves to input"), "{error}");
        assert_eq!(std::fs::read(&output).unwrap(), b"container");
        assert_eq!(std::fs::read(&manifest_path).unwrap(), rows.as_bytes());
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn merge_manifest_read_failure_is_not_silently_ignored() {
        let dir = merge_dir("manifest-read-error");
        let output = dir.join("output.hsh");
        let existing = dir.join("existing.hsh");
        let manifest = dir.join("manifest.tsv");
        std::fs::write(&existing, b"existing-pack").unwrap();
        std::fs::create_dir(&manifest).unwrap();
        let command = Command::MergeManifest {
            output,
            existing,
            manifest,
            allow_partial: false,
        };

        let error = super::reject_aliases(&command).unwrap_err();

        assert!(error.contains("read manifest"), "{error}");
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn merge_manifest_writes_the_fingerprint_sidecar() {
        let _host = HostGuard::new();
        let dir = merge_dir("manifest-sidecar");
        let existing = existing_empty_pack(&dir);
        super::apply_default_profile();
        std::fs::write(
            super::fingerprint_path(&existing),
            format!(
                "{}\n",
                super::hex(&riptide_shader::emit::translation_fingerprint())
            ),
        )
        .unwrap();
        let manifest = dir.join("manifest.tsv");
        std::fs::write(&manifest, "container\tnode_mask\tpso_flags\texpected-key\n").unwrap();
        let output = dir.join("merged.hsh");

        let exit = super::merge_manifest(output.clone(), existing, manifest, false);

        assert_eq!(exit, ExitCode::SUCCESS);
        assert!(output.exists());
        let sidecar = super::fingerprint_path(&output);
        assert_eq!(
            std::fs::read_to_string(&sidecar).unwrap(),
            format!(
                "{}\n",
                super::hex(&riptide_shader::emit::translation_fingerprint())
            )
        );
        let _ = std::fs::remove_dir_all(dir);
    }

    /// The parallel merge is the serial merge, observed: same entry bytes, same
    /// counters and the same message order, on a manifest with a duplicate, a
    /// read failure, a key mismatch and a node-masked row.
    #[test]
    fn parallel_and_serial_manifests_build_identical_packs() {
        let _host = HostGuard::new();
        let dir = merge_dir("manifest-identity");
        let profile = amd_profile();
        let write = |name: &str, bytes: &[u8]| {
            let path = dir.join(name);
            std::fs::write(&path, bytes).unwrap();
            path
        };
        let a = write("a.bin", b"container a");
        let b = write("b.bin", b"container b");
        let c = write("c.bin", b"container c");
        let d = write("d.bin", b"container d");
        let e = write("e.bin", b"container e");
        let missing = dir.join("missing.bin");
        let expected_d: String = riptide_render::roots::native_pack_key_for_profile(
            profile,
            riptide_shader::HwStage::Cs,
            b"container d",
            super::key_node_mask(riptide_pack::Stage::Cs, 0),
            0,
        )
        .unwrap()
        .hash
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect();
        let text = format!(
            "{}\t0\t0\n{}\t0\t0\n{}\t0\t0\n{}\t0\t0\n{}\t0\t0\tdeadbeef\n{}\t0\t0\t{expected_d}\n{}\t1\t7\n",
            a.display(),
            b.display(),
            a.display(),
            missing.display(),
            c.display(),
            d.display(),
            e.display(),
        );
        let rows = parse_manifest(&text).unwrap();

        let translate_row = |_container: &[u8]| Ok::<_, String>(fake_host());
        let verify_row = |_dxil: &[u8]| -> Result<(), Vec<String>> { Ok(()) };
        // The serial reference is the plain row-by-row loop the parallel merge
        // replaced: prepare then commit, in manifest order.
        let run_serial = || {
            let mut builder = PackBuilder::default();
            let mut counts = MergeCounts::default();
            let mut messages = Vec::new();
            for row in &rows {
                let outcome = prepare_manifest_row(
                    &row.input,
                    row.node_mask,
                    row.pso_flags,
                    row.expected.as_deref(),
                    row.line,
                    profile,
                    &translate_row,
                    &verify_row,
                );
                counts.record(commit_manifest_row(
                    &mut builder,
                    profile,
                    outcome,
                    &mut |m| {
                        messages.push(m.to_owned());
                    },
                ));
            }
            let (bytes, _) = builder.build().unwrap();
            (bytes, counts, messages)
        };
        let run_parallel = |threads: usize| {
            let mut builder = PackBuilder::default();
            let mut messages = Vec::new();
            let counts = merge_manifest_rows(
                &mut builder,
                &rows,
                profile,
                threads,
                &translate_row,
                &verify_row,
                &mut |message| messages.push(message.to_owned()),
            );
            let (bytes, _) = builder.build().unwrap();
            (bytes, counts, messages)
        };

        let serial = run_serial();
        let parallel = run_parallel(4);
        assert_eq!(serial.0, parallel.0, "pack bytes differ");
        assert_eq!(serial.1, parallel.1, "counts differ");
        assert_eq!(serial.2, parallel.2, "message order differs");
        assert_eq!(
            serial.1,
            MergeCounts {
                merged: 4,
                failed: 1,
                mismatch: 1,
                duplicate: 1,
            }
        );
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn manifest_parser_accepts_three_and_four_columns() {
        let text = concat!(
            "  # indented comment\n",
            "\n",
            "\u{feff}container\tnode_mask\tpso_flags\texpected-key\n",
            "a.xsc\t0\t0\n",
            "b.xsc\t0x7\t19\tdeadbeef\n",
            "c.xsc\t1\t2\t\n",
            "container\t0\t0\n",
        );
        assert_eq!(
            parse_manifest(text).unwrap(),
            vec![
                ManifestRow {
                    input: "a.xsc".into(),
                    node_mask: 0,
                    pso_flags: 0,
                    expected: None,
                    line: 4,
                },
                ManifestRow {
                    input: "b.xsc".into(),
                    node_mask: 7,
                    pso_flags: 19,
                    expected: Some("deadbeef".into()),
                    line: 5,
                },
                ManifestRow {
                    input: "c.xsc".into(),
                    node_mask: 1,
                    pso_flags: 2,
                    expected: None,
                    line: 6,
                },
                ManifestRow {
                    input: "container".into(),
                    node_mask: 0,
                    pso_flags: 0,
                    expected: None,
                    line: 7,
                },
            ]
        );
    }

    #[test]
    fn manifest_parser_rejects_a_non_numeric_node_mask() {
        assert_eq!(
            parse_manifest("# comment\ncontainer\tnotanumber\t0\n").unwrap_err(),
            "manifest line 2: node mask \"notanumber\" is not a number"
        );
    }

    #[test]
    fn manifest_parser_rejects_a_non_numeric_flag() {
        assert_eq!(
            parse_manifest("container\t0\tnope\n").unwrap_err(),
            "manifest line 1: flags \"nope\" is not a number"
        );
    }

    #[test]
    fn manifest_parser_rejects_a_two_column_row() {
        assert_eq!(
            parse_manifest("container\t0\n").unwrap_err(),
            "manifest line 1: expected 3 or 4 tab-separated columns, found 2"
        );
    }

    #[test]
    fn manifest_parser_rejects_a_five_column_row() {
        assert_eq!(
            parse_manifest("container\t0\t0\tabc\textra\n").unwrap_err(),
            "manifest line 1: expected 3 or 4 tab-separated columns, found 5"
        );
    }

    #[test]
    fn merge_manifest_rejects_a_malformed_row_before_writing() {
        let _host = HostGuard::new();
        let dir = merge_dir("manifest-malformed");
        let existing = existing_empty_pack(&dir);
        super::apply_default_profile();
        std::fs::write(
            super::fingerprint_path(&existing),
            format!(
                "{}\n",
                super::hex(&riptide_shader::emit::translation_fingerprint())
            ),
        )
        .unwrap();
        let manifest = dir.join("manifest.tsv");
        std::fs::write(&manifest, "container\tnotanumber\t0\n").unwrap();
        let output = dir.join("merged.hsh");

        for allow_partial in [false, true] {
            let exit = super::merge_manifest(
                output.clone(),
                existing.clone(),
                manifest.clone(),
                allow_partial,
            );
            assert_eq!(
                exit,
                ExitCode::from(1),
                "allow_partial={allow_partial}: a malformed row is not a row failure"
            );
            assert!(
                !output.exists(),
                "allow_partial={allow_partial}: output pack was written"
            );
        }
        let _ = std::fs::remove_dir_all(dir);
    }

    fn merge_dir(name: &str) -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "native-pack-merge-source-{}-{name}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn existing_empty_pack(dir: &std::path::Path) -> std::path::PathBuf {
        let existing = dir.join("existing.hsh");
        let (empty, _) = riptide_pack::PackBuilder::default().build().unwrap();
        std::fs::write(&existing, empty).unwrap();
        existing
    }

    #[test]
    fn merge_refuses_an_existing_pack_without_a_sidecar() {
        let dir = merge_dir("missing");
        let existing = existing_empty_pack(&dir);

        let error = super::check_merge_source(&existing).unwrap_err();
        assert!(error.contains("has no fingerprint sidecar"), "{error}");
        assert!(error.contains("rebuild it with `native_pack"), "{error}");
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn merge_refuses_a_stale_existing_sidecar() {
        let _host = HostGuard::new();
        let dir = merge_dir("stale");
        let existing = existing_empty_pack(&dir);
        let built = [0xde, 0xad, 0xbe, 0xef];
        std::fs::write(
            super::fingerprint_path(&existing),
            format!("{}\n", super::hex(&built)),
        )
        .unwrap();
        let current = riptide_shader::emit::translation_fingerprint();

        let error = super::check_merge_source(&existing).unwrap_err();
        assert!(
            error.contains(&format!("built with fingerprint {}", super::hex(&built))),
            "{error}"
        );
        assert!(
            error.contains(&format!("current fingerprint is {}", super::hex(&current))),
            "{error}"
        );
        assert!(
            error.contains("native_pack <container> <out.hsh>"),
            "{error}"
        );
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn merge_refuses_a_malformed_existing_sidecar() {
        let dir = merge_dir("malformed");
        let existing = existing_empty_pack(&dir);
        std::fs::write(super::fingerprint_path(&existing), b"zz\n").unwrap();

        let error = super::check_merge_source(&existing).unwrap_err();
        assert!(error.contains("contains a non-hex character"), "{error}");
        assert!(error.contains("merge refused"), "{error}");
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn merge_accepts_a_matching_existing_sidecar() {
        let _host = HostGuard::new();
        let dir = merge_dir("matching");
        let existing = existing_empty_pack(&dir);
        std::fs::write(
            super::fingerprint_path(&existing),
            format!(
                "{}\n",
                super::hex(&riptide_shader::emit::translation_fingerprint())
            ),
        )
        .unwrap();

        assert_eq!(super::check_merge_source(&existing), Ok(()));
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn fingerprint_sidecar_is_one_hex_line_beside_the_pack() {
        let _host = HostGuard::new();
        let output = std::env::temp_dir().join(format!(
            "native-pack-fingerprint-{}.hsh",
            std::process::id()
        ));
        let sidecar = super::fingerprint_path(&output);
        let _ = std::fs::remove_file(&sidecar);
        super::write_fingerprint_sidecar(&output).unwrap();
        assert_eq!(
            std::fs::read_to_string(&sidecar).unwrap(),
            format!(
                "{}\n",
                super::hex(&riptide_shader::emit::translation_fingerprint())
            )
        );
        assert!(sidecar.to_string_lossy().ends_with(".hsh.fingerprint"));
        let _ = std::fs::remove_file(sidecar);
    }

    #[test]
    fn pack_line_reports_the_first_key_and_match() {
        let line = PackLine {
            stage: Some(riptide_pack::Stage::Cs),
            first: Some("0011223344556677".into()),
            key: Some("8899aabbccddeeff".into()),
            matches: true,
        };
        assert_eq!(
            line.render(),
            "NATIVE-PACK pack stage=CS first=0011223344556677 key=8899aabbccddeeff match=true"
        );
        let empty = PackLine {
            stage: None,
            first: None,
            key: None,
            matches: false,
        };
        assert_eq!(
            empty.render(),
            "NATIVE-PACK pack stage=- first=- key=- match=false"
        );
    }
}
