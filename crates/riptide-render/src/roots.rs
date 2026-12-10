//! The translated shader's user-data remap.
//!
//! [HostShader::user_data] is the only authority for which console user-data
//! dword comes from which title root binding. The bind path must not derive
//! offsets: it walks the declarations, resolves each against the title's root
//! state, and fails by name when a declaration cannot be expressed.

use crate::host::{self, HostWaves};
use riptide_pack::{PackBuilder, PackError, PipelineKey, Stage};
use riptide_shader::RootType;
use riptide_shader::emit::HostShader;
use riptide_shader::native::HwStage;

/// The translation-affecting bytes that join the console container in the pack
/// key: the caller's pipeline state and the translator's own fingerprint. The
/// offline builder and the runtime both call this, so a translator or settings
/// change misses instead of serving an old translation.
pub fn native_pack_flags(node_mask: u32, flags: u32) -> Vec<u8> {
    native_pack_flags_with(
        node_mask,
        flags,
        &riptide_shader::emit::translation_fingerprint(),
    )
}

/// The same bytes under a caller-supplied fingerprint. The runtime looks a pack
/// up under the fingerprint the pack was BUILT with (its sidecar), so a device
/// whose caps differ from the builder's still finds the entries; the packer
/// keeps using its own fingerprint, so existing packs keep their keys.
pub fn native_pack_flags_with(node_mask: u32, flags: u32, fingerprint: &[u8]) -> Vec<u8> {
    let mut out = b"riptide-native-v1".to_vec();
    out.extend_from_slice(&node_mask.to_le_bytes());
    out.extend_from_slice(&flags.to_le_bytes());
    out.extend_from_slice(fingerprint);
    out
}

/// The pack stage for a translated stage. The front end emits these four.
pub fn native_pack_stage(stage: HwStage) -> Option<Stage> {
    Some(match stage {
        HwStage::Vs => Stage::Vs,
        HwStage::Ps => Stage::Ps,
        HwStage::Cs => Stage::Cs,
        HwStage::Ms => Stage::Ms,
        _ => return None,
    })
}

/// The pack key: console container bytes, pipeline state and translator
/// fingerprint.
pub fn native_pack_key(
    stage: HwStage,
    container: &[u8],
    node_mask: u32,
    flags: u32,
) -> Option<PipelineKey> {
    native_pack_key_with(
        stage,
        container,
        node_mask,
        flags,
        &riptide_shader::emit::translation_fingerprint(),
    )
}

/// The pack key under a caller-supplied build fingerprint (the pack's sidecar),
/// so a runtime whose device caps differ still derives the builder's key.
pub fn native_pack_key_with(
    stage: HwStage,
    container: &[u8],
    node_mask: u32,
    flags: u32,
    fingerprint: &[u8],
) -> Option<PipelineKey> {
    let stage = native_pack_stage(stage)?;
    Some(PipelineKey::derive(
        stage,
        container,
        &native_pack_flags_with(node_mask, flags, fingerprint),
    ))
}

/// Apply `profile` and derive the pack key a merge row is stored under.
///
/// The translator's fingerprint includes the host wave cap, so the profile is
/// part of the key. The runtime applies its adapter's profile
/// ([`host::configure_vendor`]) before it derives the lookup key; a row keyed
/// under another profile is not found. The unknown-host profile (wave 0) is its
/// own profile and matches neither a 32-lane nor a 64-lane host.
pub fn native_pack_key_for_profile(
    profile: HostWaves,
    stage: HwStage,
    container: &[u8],
    node_mask: u32,
    flags: u32,
) -> Option<PipelineKey> {
    host::apply(profile);
    native_pack_key(stage, container, node_mask, flags)
}

/// Apply `profile` and merge one translated row into `builder`. This is the
/// single row-key path `native_pack --merge` and `--merge-manifest` use, so a
/// pack built for one host profile cannot be keyed for another.
pub fn native_pack_add_for_profile(
    builder: &mut PackBuilder,
    profile: HostWaves,
    stage: Stage,
    container: &[u8],
    node_mask: u32,
    flags: u32,
    blob: Vec<u8>,
) -> Result<PipelineKey, PackError> {
    host::apply(profile);
    builder.add(stage, container, &native_pack_flags(node_mask, flags), blob)
}

/// What the title bound at one root parameter, in the terms the translated
/// shader's declarations use.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TitleRoot {
    /// A descriptor table: the byte offset of its first descriptor in the
    /// bound shader-visible heap (the console's table address).
    Table { offset: u64 },
    /// A root-constants parameter.
    Constants(Vec<u32>),
    /// A root CBV/SRV/UAV: its GPU virtual address.
    View { address: u64 },
    /// Any other root binding (a heap pointer, an immediate sampler).
    Other,
}

impl TitleRoot {
    fn name(&self) -> &'static str {
        match self {
            Self::Table { .. } => "table",
            Self::Constants(_) => "constants",
            Self::View { .. } => "view",
            Self::Other => "other",
        }
    }
}

/// Why a translated shader's user data cannot be built from the title's bindings.
#[derive(Debug, PartialEq, Eq, thiserror::Error)]
pub enum RootMapError {
    #[error("user-data {index} comes from title root {slot}, which the title has not set")]
    MissingTitle { index: u32, slot: u8 },
    #[error(
        "user-data {index} is declared from a {expected} at title root {slot}, but the title bound a {found}"
    )]
    KindMismatch {
        index: u32,
        slot: u8,
        expected: &'static str,
        found: &'static str,
    },
    #[error(
        "user-data {index} reads dword {dword} of title root {slot}, which has only {len} dwords"
    )]
    DwordOutOfRange {
        index: u32,
        slot: u8,
        dword: u32,
        len: usize,
    },
    #[error("user-data dword {index} is declared twice")]
    Duplicate { index: u32 },
    #[error("user-data dword {index} is outside the {len}-dword b0 parameter")]
    OutOfRange { index: u32, len: usize },
    #[error("a title table at root {slot} has byte offset {offset:#x}, which does not fit 32 bits")]
    TableOffsetTooLarge { slot: u8, offset: u64 },
    #[error(
        "a {kind} binding at title root {slot} cannot be expressed in the translated signature"
    )]
    Unsupported { slot: u8, kind: &'static str },
}

fn declared_name(root: RootType) -> &'static str {
    match root {
        RootType::Table => "table",
        RootType::Constants => "constants",
        RootType::Descriptor => "root descriptor address",
        RootType::ImmediateSampler => "immediate sampler",
        RootType::ResourceHeap => "resource heap",
        RootType::SamplerHeap => "sampler heap",
        RootType::Other(_) => "host value",
    }
}

/// Build the translated shader's `b0` dwords from the title's root state.
///
/// `roots[slot]` is what the title bound at that root parameter.
pub fn map_user_data(
    host: &HostShader,
    roots: &[Option<TitleRoot>],
) -> Result<Vec<u32>, RootMapError> {
    let len = host.user_data_dwords() as usize;
    let mut out = vec![0; len];
    let mut seen = vec![false; len];
    for user in &host.user_data {
        let index = user.index as usize;
        if index >= len {
            return Err(RootMapError::OutOfRange {
                index: user.index,
                len,
            });
        }
        if seen[index] {
            return Err(RootMapError::Duplicate { index: user.index });
        }
        let root = roots.get(usize::from(user.slot)).and_then(Option::as_ref);
        let value = match user.root {
            RootType::Table => match root {
                Some(TitleRoot::Table { offset }) => {
                    u32::try_from(*offset).map_err(|_| RootMapError::TableOffsetTooLarge {
                        slot: user.slot,
                        offset: *offset,
                    })?
                }
                Some(found) => {
                    return Err(RootMapError::KindMismatch {
                        index: user.index,
                        slot: user.slot,
                        expected: "table",
                        found: found.name(),
                    });
                }
                None => {
                    return Err(RootMapError::MissingTitle {
                        index: user.index,
                        slot: user.slot,
                    });
                }
            },
            RootType::Constants => match root {
                Some(TitleRoot::Constants(values)) => {
                    *values
                        .get(user.dword as usize)
                        .ok_or(RootMapError::DwordOutOfRange {
                            index: user.index,
                            slot: user.slot,
                            dword: user.dword,
                            len: values.len(),
                        })?
                }
                Some(found) => {
                    return Err(RootMapError::KindMismatch {
                        index: user.index,
                        slot: user.slot,
                        expected: "constants",
                        found: found.name(),
                    });
                }
                None => {
                    return Err(RootMapError::MissingTitle {
                        index: user.index,
                        slot: user.slot,
                    });
                }
            },
            other => {
                return Err(RootMapError::Unsupported {
                    slot: user.slot,
                    kind: declared_name(other),
                });
            }
        };
        out[index] = value;
        seen[index] = true;
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use riptide_shader::HwStage;
    use riptide_shader::emit::UserData;

    fn host_shader(user_data: Vec<UserData>) -> HostShader {
        HostShader {
            stage: HwStage::Cs,
            dxil: Vec::new(),
            user_data,
            samplers: Vec::new(),
            static_samplers: Vec::new(),
            root_cbvs: Vec::new(),
            root_srvs: Vec::new(),
            root_uavs: Vec::new(),
            root_indexed_views: Vec::new(),
            buffer_kinds: Vec::new(),
        }
    }

    fn data(index: u32, slot: u8, root: RootType, dword: u32) -> UserData {
        UserData {
            index,
            slot,
            root,
            dword,
        }
    }

    #[test]
    fn the_declaration_names_the_b0_dword() {
        let host = host_shader(vec![data(4, 0, RootType::Table, 0)]);
        assert_eq!(host.user_data_dwords(), 8);
        let dwords = map_user_data(&host, &[Some(TitleRoot::Table { offset: 0x60 })]).unwrap();
        assert_eq!(dwords.len(), 8);
        assert_eq!(dwords[4], 0x60, "b0[4] is the declared dword, not a guess");
        assert_eq!(&dwords[..4], &[0, 0, 0, 0]);

        let constants = host_shader(vec![data(0, 1, RootType::Constants, 2)]);
        let dwords = map_user_data(
            &constants,
            &[None, Some(TitleRoot::Constants(vec![7, 8, 9]))],
        )
        .unwrap();
        assert_eq!(dwords[0], 9);
    }

    #[test]
    fn an_out_of_range_user_data_index_fails_without_panicking() {
        let host = host_shader(vec![data(u32::MAX, 0, RootType::Table, 0)]);
        assert_eq!(host.user_data_dwords(), 64);
        assert_eq!(
            map_user_data(&host, &[Some(TitleRoot::Table { offset: 0 })]),
            Err(RootMapError::OutOfRange {
                index: u32::MAX,
                len: 64
            })
        );
    }

    #[test]
    fn a_duplicate_user_data_dword_fails_by_name() {
        let host = host_shader(vec![
            data(4, 0, RootType::Table, 0),
            data(4, 0, RootType::Table, 0),
        ]);
        let error = map_user_data(&host, &[Some(TitleRoot::Table { offset: 0x60 })]).unwrap_err();
        assert_eq!(error, RootMapError::Duplicate { index: 4 });
        assert!(error.to_string().contains("declared twice"));
    }

    #[test]
    fn a_constants_dword_past_the_binding_fails_with_its_length() {
        let host = host_shader(vec![data(0, 1, RootType::Constants, 2)]);
        let error = map_user_data(&host, &[None, Some(TitleRoot::Constants(vec![7]))]).unwrap_err();
        assert_eq!(
            error,
            RootMapError::DwordOutOfRange {
                index: 0,
                slot: 1,
                dword: 2,
                len: 1,
            }
        );
        assert!(error.to_string().contains("has only 1"));
    }

    #[test]
    fn a_mismatched_title_binding_fails_by_name() {
        let host = host_shader(vec![data(4, 0, RootType::Table, 0)]);
        let error = map_user_data(&host, &[Some(TitleRoot::Constants(vec![0]))]).unwrap_err();
        assert_eq!(
            error,
            RootMapError::KindMismatch {
                index: 4,
                slot: 0,
                expected: "table",
                found: "constants",
            }
        );
        assert!(error.to_string().contains("title bound a constants"));

        let error = map_user_data(&host, &[None]).unwrap_err();
        assert_eq!(error, RootMapError::MissingTitle { index: 4, slot: 0 });
    }

    #[test]
    fn an_unexpressible_declaration_fails_by_name() {
        let host = host_shader(vec![data(0, 0, RootType::Descriptor, 0)]);
        let error = map_user_data(&host, &[Some(TitleRoot::View { address: 1 })]).unwrap_err();
        assert_eq!(
            error,
            RootMapError::Unsupported {
                slot: 0,
                kind: "root descriptor address",
            }
        );
        assert!(error.to_string().contains("cannot be expressed"));
    }

    #[test]
    fn an_oversized_table_offset_fails_without_a_remap() {
        let host = host_shader(vec![data(4, 3, RootType::Table, 0)]);
        let offset = u64::from(u32::MAX) + 1;
        let roots = [None, None, None, Some(TitleRoot::Table { offset })];
        let result = map_user_data(&host, &roots);
        assert_eq!(
            result,
            Err(RootMapError::TableOffsetTooLarge { slot: 3, offset })
        );
        let error = result.unwrap_err();
        assert!(error.to_string().contains("does not fit 32 bits"));
    }

    #[test]
    fn the_title_cbv_is_a_descriptor_not_a_user_data_offset() {
        // #53's image_sample instruction has its unorm bit clear, so the
        // title's CBV holds the inverse dimensions; the binding must pass the
        // CBV descriptor unchanged. It is a heap descriptor, not a user-data
        // dword, so the remap only names the table offset.
        let host = host_shader(vec![data(4, 0, RootType::Table, 0)]);
        let dwords = map_user_data(&host, &[Some(TitleRoot::Table { offset: 0x60 })]).unwrap();
        assert_eq!(dwords[4], 0x60);
        assert_eq!(dwords.iter().filter(|&&word| word != 0).count(), 1);
    }

    #[test]
    fn the_pack_key_covers_state_stage_and_container() {
        let container = b"console-bytes";
        let base = native_pack_key(HwStage::Cs, container, 1, 0).unwrap();
        assert_eq!(base, native_pack_key(HwStage::Cs, container, 1, 0).unwrap());
        assert_ne!(base, native_pack_key(HwStage::Cs, container, 2, 0).unwrap());
        assert_ne!(base, native_pack_key(HwStage::Cs, container, 1, 1).unwrap());
        assert_ne!(base.stage, Stage::Ps);
        assert_eq!(native_pack_stage(HwStage::Vs), Some(Stage::Vs));
        assert_eq!(native_pack_stage(HwStage::Ls), None);
        assert!(native_pack_flags(1, 0) != native_pack_flags(1, 1));
    }
}
