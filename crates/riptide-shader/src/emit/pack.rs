//! The pack entry for a translated shader: the DXIL container plus every
//! binding declaration the host needs ([`HostShader`]). The key is the console
//! container and the caller's flags (`riptide-render::roots`); this encoding is
//! the value.
//!
//! The layout is versioned and length-prefixed; a truncated or foreign entry
//! is refused, never partially decoded.

use crate::RootType;
use crate::emit::{BufferKind, BufferKindEntry, HostShader, StaticSampler, UserData};
use crate::native::HwStage;
use crate::resource::RootIndexedView;

const MAGIC: &[u8; 4] = b"RTHS";
const VERSION: u32 = 1;
const USER_RECORD_BYTES: usize = 3 * 4 + 1;
const SAMPLER_RECORD_BYTES: usize = 4 * 4;
const STATIC_SAMPLER_RECORD_BYTES: usize = 10 * 4;
const INDEXED_VIEW_RECORD_BYTES: usize = 2 * 8 + 3 + 2 * 4;
const BUFFER_KIND_RECORD_BYTES: usize = 1 + 4 + 1 + 4;

/// Why a pack entry cannot be decoded.
#[derive(Debug, PartialEq, Eq, thiserror::Error)]
pub enum PackError {
    #[error("not a translated-shader entry")]
    BadMagic,
    #[error("unsupported translated-shader entry version {0}")]
    UnsupportedVersion(u32),
    #[error("truncated translated-shader entry")]
    Truncated,
    #[error("unknown stage {0}")]
    BadStage(u8),
    #[error("unknown root kind {0}")]
    BadRoot(u32),
    #[error("user-data index {index} exceeds the {max}-dword limit")]
    UserDataIndexTooLarge { index: u32, max: u32 },
    #[error("unknown buffer kind {0}")]
    BadBufferKind(u8),
}

fn stage_code(stage: HwStage) -> u8 {
    match stage {
        HwStage::Vs => 0,
        HwStage::Ps => 1,
        HwStage::Cs => 2,
        HwStage::Gs => 3,
        HwStage::Hs => 4,
        HwStage::Es => 5,
        HwStage::Ls => 6,
        HwStage::Ms => 7,
    }
}

fn stage_from(code: u8) -> Result<HwStage, PackError> {
    Ok(match code {
        0 => HwStage::Vs,
        1 => HwStage::Ps,
        2 => HwStage::Cs,
        3 => HwStage::Gs,
        4 => HwStage::Hs,
        5 => HwStage::Es,
        6 => HwStage::Ls,
        7 => HwStage::Ms,
        other => return Err(PackError::BadStage(other)),
    })
}

fn root_code(root: RootType) -> u32 {
    match root {
        RootType::Constants => 0,
        RootType::Descriptor => 1,
        RootType::Table => 2,
        RootType::ImmediateSampler => 3,
        RootType::ResourceHeap => 4,
        RootType::SamplerHeap => 5,
        RootType::Other(kind) => 6 + kind,
    }
}

fn root_from(code: u32) -> Result<RootType, PackError> {
    Ok(match code {
        0 => RootType::Constants,
        1 => RootType::Descriptor,
        2 => RootType::Table,
        3 => RootType::ImmediateSampler,
        4 => RootType::ResourceHeap,
        5 => RootType::SamplerHeap,
        other => RootType::Other(other - 6),
    })
}

/// Encode one [`HostShader`] as a pack entry.
pub fn encode_host_shader(host: &HostShader) -> Vec<u8> {
    let mut out = MAGIC.to_vec();
    out.extend_from_slice(&VERSION.to_le_bytes());
    out.push(stage_code(host.stage));
    out.extend_from_slice(&(host.dxil.len() as u32).to_le_bytes());
    out.extend_from_slice(&host.dxil);
    out.extend_from_slice(&(host.user_data.len() as u32).to_le_bytes());
    for user in &host.user_data {
        out.extend_from_slice(&user.index.to_le_bytes());
        out.push(user.slot);
        out.extend_from_slice(&root_code(user.root).to_le_bytes());
        out.extend_from_slice(&user.dword.to_le_bytes());
    }
    out.extend_from_slice(&(host.samplers.len() as u32).to_le_bytes());
    for sampler in &host.samplers {
        for word in sampler {
            out.extend_from_slice(&word.to_le_bytes());
        }
    }
    out.extend_from_slice(&(host.static_samplers.len() as u32).to_le_bytes());
    for sampler in &host.static_samplers {
        for word in [
            sampler.filter,
            sampler.address[0],
            sampler.address[1],
            sampler.address[2],
            sampler.mip_lod_bias.to_bits(),
            sampler.max_anisotropy,
            sampler.comparison,
            sampler.border,
            sampler.min_lod.to_bits(),
            sampler.max_lod.to_bits(),
        ] {
            out.extend_from_slice(&word.to_le_bytes());
        }
    }
    for slots in [&host.root_cbvs, &host.root_srvs, &host.root_uavs] {
        out.extend_from_slice(&(slots.len() as u32).to_le_bytes());
        out.extend_from_slice(slots);
    }
    out.extend_from_slice(&(host.root_indexed_views.len() as u32).to_le_bytes());
    for view in &host.root_indexed_views {
        out.extend_from_slice(&(view.load.0 as u64).to_le_bytes());
        out.extend_from_slice(&(view.load.1 as u64).to_le_bytes());
        out.push(view.table_slot);
        out.push(view.constant_slot);
        out.extend_from_slice(&view.constant_dword.to_le_bytes());
        out.extend_from_slice(&view.byte_offset.to_le_bytes());
        out.push(view.shift);
    }
    // Appended after the versioned fields so an older entry (no buffer kinds)
    // still decodes: the decoder treats a missing array as empty.
    out.extend_from_slice(&(host.buffer_kinds.len() as u32).to_le_bytes());
    for entry in &host.buffer_kinds {
        out.push(entry.slot);
        out.extend_from_slice(&entry.byte_offset.to_le_bytes());
        let (tag, stride) = match entry.kind {
            BufferKind::Raw => (0u8, 0u32),
            BufferKind::Typed => (1, 0),
            BufferKind::Structured(stride) => (2, stride),
            BufferKind::Cbv => (3, 0),
        };
        out.push(tag);
        out.extend_from_slice(&stride.to_le_bytes());
    }
    out
}

struct Reader<'a> {
    bytes: &'a [u8],
    at: usize,
}

impl<'a> Reader<'a> {
    fn take(&mut self, len: usize) -> Result<&'a [u8], PackError> {
        let end = self.at.checked_add(len).ok_or(PackError::Truncated)?;
        let slice = self.bytes.get(self.at..end).ok_or(PackError::Truncated)?;
        self.at = end;
        Ok(slice)
    }

    fn u8(&mut self) -> Result<u8, PackError> {
        Ok(self.take(1)?[0])
    }

    fn u32(&mut self) -> Result<u32, PackError> {
        Ok(u32::from_le_bytes(
            self.take(4)?.try_into().expect("four bytes"),
        ))
    }

    fn u64(&mut self) -> Result<u64, PackError> {
        Ok(u64::from_le_bytes(
            self.take(8)?.try_into().expect("eight bytes"),
        ))
    }

    fn count(&mut self) -> Result<usize, PackError> {
        usize::try_from(self.u32()?).map_err(|_| PackError::Truncated)
    }

    fn array_count(&mut self, record_bytes: usize) -> Result<usize, PackError> {
        let count = self.count()?;
        if count > (self.bytes.len() - self.at) / record_bytes {
            return Err(PackError::Truncated);
        }
        Ok(count)
    }
}

/// Decode one [`HostShader`] pack entry.
pub fn decode_host_shader(bytes: &[u8]) -> Result<HostShader, PackError> {
    let mut reader = Reader { bytes, at: 0 };
    if reader.take(4)? != MAGIC {
        return Err(PackError::BadMagic);
    }
    let version = reader.u32()?;
    if version != VERSION {
        return Err(PackError::UnsupportedVersion(version));
    }
    let stage = stage_from(reader.u8()?)?;
    let dxil_len = reader.count()?;
    let dxil = reader.take(dxil_len)?.to_vec();
    let user_count = reader.array_count(USER_RECORD_BYTES)?;
    let mut user_data = Vec::with_capacity(user_count);
    for _ in 0..user_count {
        let index = reader.u32()?;
        if index >= super::MAX_USER_DATA_DWORDS {
            return Err(PackError::UserDataIndexTooLarge {
                index,
                max: super::MAX_USER_DATA_DWORDS,
            });
        }
        user_data.push(UserData {
            index,
            slot: reader.u8()?,
            root: root_from(reader.u32()?)?,
            dword: reader.u32()?,
        });
    }
    let sampler_count = reader.array_count(SAMPLER_RECORD_BYTES)?;
    let mut samplers = Vec::with_capacity(sampler_count);
    for _ in 0..sampler_count {
        let mut words = [0u32; 4];
        for word in &mut words {
            *word = reader.u32()?;
        }
        samplers.push(words);
    }
    let static_count = reader.array_count(STATIC_SAMPLER_RECORD_BYTES)?;
    let mut static_samplers = Vec::with_capacity(static_count);
    for _ in 0..static_count {
        let filter = reader.u32()?;
        let address = [reader.u32()?, reader.u32()?, reader.u32()?];
        let mip_lod_bias = f32::from_bits(reader.u32()?);
        let max_anisotropy = reader.u32()?;
        let comparison = reader.u32()?;
        let border = reader.u32()?;
        let min_lod = f32::from_bits(reader.u32()?);
        let max_lod = f32::from_bits(reader.u32()?);
        static_samplers.push(StaticSampler {
            filter,
            address,
            mip_lod_bias,
            max_anisotropy,
            comparison,
            border,
            min_lod,
            max_lod,
        });
    }
    let mut slots = [Vec::new(), Vec::new(), Vec::new()];
    for slot in &mut slots {
        let len = reader.count()?;
        *slot = reader.take(len)?.to_vec();
    }
    let [root_cbvs, root_srvs, root_uavs] = slots;
    let indexed_count = reader.array_count(INDEXED_VIEW_RECORD_BYTES)?;
    let mut root_indexed_views = Vec::with_capacity(indexed_count);
    for _ in 0..indexed_count {
        root_indexed_views.push(RootIndexedView {
            load: (reader.u64()? as usize, reader.u64()? as usize),
            table_slot: reader.u8()?,
            constant_slot: reader.u8()?,
            constant_dword: reader.u32()?,
            byte_offset: reader.u32()?,
            shift: reader.u8()?,
        });
    }
    // An older entry ends here: no buffer kinds, and the loader falls back to
    // the V# format. A newer entry carries the shader's declared kinds.
    let mut buffer_kinds = Vec::new();
    if reader.at < bytes.len() {
        let kind_count = reader.array_count(BUFFER_KIND_RECORD_BYTES)?;
        buffer_kinds.reserve(kind_count);
        for _ in 0..kind_count {
            let slot = reader.u8()?;
            let byte_offset = reader.u32()?;
            let tag = reader.u8()?;
            let stride = reader.u32()?;
            let kind = match tag {
                0 => BufferKind::Raw,
                1 => BufferKind::Typed,
                2 => BufferKind::Structured(stride),
                3 => BufferKind::Cbv,
                other => return Err(PackError::BadBufferKind(other)),
            };
            buffer_kinds.push(BufferKindEntry {
                slot,
                byte_offset,
                kind,
            });
        }
    }
    if reader.at != bytes.len() {
        return Err(PackError::Truncated);
    }
    Ok(HostShader {
        stage,
        dxil,
        user_data,
        samplers,
        static_samplers,
        root_cbvs,
        root_srvs,
        root_uavs,
        root_indexed_views,
        buffer_kinds,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::resource::RootIndexedView;

    fn host() -> HostShader {
        HostShader {
            stage: HwStage::Cs,
            dxil: vec![0xBC, 0xC0, 0xDE, 0x21, 0x0C],
            user_data: vec![UserData {
                index: 4,
                slot: 0,
                root: RootType::Table,
                dword: 0,
            }],
            samplers: vec![[0x92, 0x00c0_0000, 0x1450_0000, 0]],
            static_samplers: vec![StaticSampler {
                filter: 0x14,
                address: [3, 3, 3],
                mip_lod_bias: 0.5,
                max_anisotropy: 1,
                comparison: 1,
                border: 0,
                min_lod: 0.0,
                max_lod: 12.0,
            }],
            root_cbvs: vec![],
            root_srvs: vec![255],
            root_uavs: vec![7],
            root_indexed_views: vec![RootIndexedView {
                load: (12, 34),
                table_slot: 2,
                constant_slot: 3,
                constant_dword: 4,
                byte_offset: 5,
                shift: 6,
            }],
            buffer_kinds: vec![
                BufferKindEntry {
                    slot: 1,
                    byte_offset: 8,
                    kind: BufferKind::Structured(16),
                },
                BufferKindEntry {
                    slot: 0,
                    byte_offset: 64,
                    kind: BufferKind::Cbv,
                },
            ],
        }
    }

    #[test]
    fn the_entry_round_trips_every_field() {
        let host = host();
        let bytes = encode_host_shader(&host);
        let decoded = decode_host_shader(&bytes).expect("decode");
        assert_eq!(decoded, host);
        assert_eq!(encode_host_shader(&decoded), bytes);
    }

    #[test]
    fn an_entry_without_buffer_kinds_still_decodes() {
        // An older pack entry ends after root_indexed_views. Dropping the
        // appended (empty) buffer-kind array must decode as no kinds, so the
        // existing pack keeps loading and the loader falls back to the V#
        // format.
        let mut host = host();
        host.buffer_kinds.clear();
        let mut bytes = encode_host_shader(&host);
        bytes.truncate(bytes.len() - 4);
        let decoded = decode_host_shader(&bytes).expect("old entry decodes");
        assert!(decoded.buffer_kinds.is_empty());
    }

    #[test]
    fn oversized_array_counts_are_truncated() {
        // RTHS v1, compute stage, empty DXIL and seven empty binding arrays.
        let mut empty = b"RTHS\x01\x00\x00\x00\x02\x00\x00\x00\x00".to_vec();
        let counts_start = empty.len();
        empty.extend_from_slice(&[0; 7 * 4]);
        for (name, field) in [
            ("user data", 0),
            ("samplers", 1),
            ("static samplers", 2),
            ("root indexed views", 6),
        ] {
            let mut bytes = empty.clone();
            let offset = counts_start + field * 4;
            bytes[offset..offset + 4].copy_from_slice(&u32::MAX.to_le_bytes());
            assert_eq!(
                decode_host_shader(&bytes),
                Err(PackError::Truncated),
                "{name}"
            );
        }
    }

    #[test]
    fn an_out_of_range_user_data_index_is_refused() {
        let mut host = host();
        host.user_data[0].index = u32::MAX;
        let bytes = encode_host_shader(&host);
        assert_eq!(
            decode_host_shader(&bytes),
            Err(PackError::UserDataIndexTooLarge {
                index: u32::MAX,
                max: 64,
            })
        );
    }

    #[test]
    fn a_foreign_or_truncated_entry_is_refused() {
        let bytes = encode_host_shader(&host());
        assert_eq!(decode_host_shader(b"NOPE"), Err(PackError::BadMagic));
        assert_eq!(
            decode_host_shader(&bytes[..bytes.len() - 1]),
            Err(PackError::Truncated)
        );
        let mut bad_version = bytes.clone();
        bad_version[4..8].copy_from_slice(&9u32.to_le_bytes());
        assert_eq!(
            decode_host_shader(&bad_version),
            Err(PackError::UnsupportedVersion(9))
        );
    }
}
