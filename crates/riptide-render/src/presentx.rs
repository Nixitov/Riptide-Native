//! Offline PresentX capture parser and submission rules. This is not a title ABI.
//!
//! #356 (the reference translator, `queue.rs:1014-1019,1191-1239`) identifies
//! the plane count, plane-array pointer and ignored parameters pointer. This
//! capture stores all three but never dereferences a pointer. The capture stride
//! must be 72 bytes (#356, the reference translator, `queue.rs:718-762`).
//! Per-plane field offsets, flags and title resource bindings are UNVERIFIED
//! in #356, so each plane is kept opaque.
//!
//! For this offline mapping, the backend must identify plane 0 as the current
//! render target; absent that evidence, return `UnverifiedRenderTarget`. Check
//! its index, format and size against the runtime back buffer (#356, the
//! reference translator, `host.rs:12436-12445,12513-12519,12822-12895`).
//! Copy/flip encoding is UNVERIFIED in #356, so reject any additional plane
//! as `UnsupportedPlane`. Preserve the backend's result: #356 records `S_OK`
//! in the reference translator but does not verify title occlusion behavior.

use thiserror::Error;

/// Byte size of a captured plane record.
pub const PLANE_STRIDE: usize = 72;

/// A checked capture of the PresentX arguments and plane records.
#[derive(Debug, PartialEq, Eq)]
pub struct Packet<'a> {
    plane_array_ptr: u64,
    parameters_ptr: u64,
    planes: &'a [[u8; PLANE_STRIDE]],
}

/// A malformed PresentX capture.
#[derive(Debug, Error, PartialEq, Eq)]
pub enum PacketError {
    #[error("PresentX capture header is shorter than 24 bytes")]
    ShortHeader,
    #[error("PresentX plane count is zero")]
    ZeroPlaneCount,
    #[error("PresentX plane count {0} exceeds the capture length limit")]
    OversizedPlaneCount(u32),
    #[error("PresentX plane-array pointer is null")]
    NullPlaneArray,
    #[error("PresentX plane stride is {0}, expected 72")]
    BadStride(u32),
    #[error("PresentX plane array is shorter than the count and stride require")]
    ShortPlaneArray,
    #[error("PresentX capture has trailing bytes after the plane array")]
    TrailingBytes,
}

impl<'a> Packet<'a> {
    /// Parses a little-endian capture: count (`u32`), stride (`u32`),
    /// plane-array address (`u64`), parameters address (`u64`), then exactly
    /// `count` copied records. The array byte length must fit in a `u32`.
    pub fn parse(bytes: &'a [u8]) -> Result<Self, PacketError> {
        let (count, bytes) = bytes.split_first_chunk().ok_or(PacketError::ShortHeader)?;
        let (stride, bytes) = bytes.split_first_chunk().ok_or(PacketError::ShortHeader)?;
        let (array_ptr, bytes) = bytes.split_first_chunk().ok_or(PacketError::ShortHeader)?;
        let (params_ptr, array) = bytes.split_first_chunk().ok_or(PacketError::ShortHeader)?;
        let count = u32::from_le_bytes(*count);
        let stride = u32::from_le_bytes(*stride);
        let plane_array_ptr = u64::from_le_bytes(*array_ptr);
        let parameters_ptr = u64::from_le_bytes(*params_ptr);

        if count == 0 {
            return Err(PacketError::ZeroPlaneCount);
        }
        if stride != PLANE_STRIDE as u32 {
            return Err(PacketError::BadStride(stride));
        }
        let array_len = count
            .checked_mul(stride)
            .and_then(|len| usize::try_from(len).ok())
            .ok_or(PacketError::OversizedPlaneCount(count))?;
        if plane_array_ptr == 0 {
            return Err(PacketError::NullPlaneArray);
        }
        match array.len().cmp(&array_len) {
            std::cmp::Ordering::Less => return Err(PacketError::ShortPlaneArray),
            std::cmp::Ordering::Greater => return Err(PacketError::TrailingBytes),
            std::cmp::Ordering::Equal => {}
        }

        let (planes, _) = array.as_chunks();
        Ok(Self {
            plane_array_ptr,
            parameters_ptr,
            planes,
        })
    }

    /// Returns the captured plane-array address as an opaque value.
    pub fn plane_array_ptr(&self) -> u64 {
        self.plane_array_ptr
    }

    /// Returns the captured, unused parameters address as an opaque value.
    pub fn parameters_ptr(&self) -> u64 {
        self.parameters_ptr
    }

    /// Returns the plane records without interpreting their contents.
    pub fn planes(&self) -> &[[u8; PLANE_STRIDE]] {
        self.planes
    }
}

/// Dimensions in pixels and the DXGI format of a resource.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct BufferDesc {
    pub width: u32,
    pub height: u32,
    pub format: u32,
}

/// The resource identified by the backend for an opaque primary plane.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RenderTarget {
    pub index: u32,
    pub desc: BufferDesc,
}

/// The backend provides facts about resources; the parser does not infer them.
pub trait PresentBackend {
    type Status;
    type Error: std::error::Error + 'static;

    /// Resolves this exact opaque record to a known back-buffer resource.
    /// Return `None` if the record has no verified identity. Do not use the
    /// current back-buffer index as a substitute for an unknown identity.
    fn render_target(&mut self, plane: &[u8; PLANE_STRIDE]) -> Option<RenderTarget>;

    /// Returns the current back-buffer index.
    fn back_buffer_index(&mut self) -> u32;

    /// Returns the actual dimensions and format of the indexed back buffer.
    fn back_buffer_desc(&mut self, index: u32) -> Option<BufferDesc>;

    /// Presents the validated current buffer and reports the actual outcome.
    /// Present options come from the backend, not from the ignored pointer.
    fn present(&mut self) -> Result<Self::Status, Self::Error>;
}

/// A parsed capture that could not be submitted, or a backend present failure.
#[derive(Debug, Error, PartialEq, Eq)]
pub enum SubmitError<E> {
    #[error("PresentX plane {index} has no verified copy or flip mapping")]
    UnsupportedPlane { index: usize },
    #[error("PresentX plane 0 does not identify a verified render target")]
    UnverifiedRenderTarget,
    #[error("PresentX target buffer {target_index} is not the current buffer {current_index}")]
    NotCurrentBackBuffer {
        target_index: u32,
        current_index: u32,
    },
    #[error("PresentX back buffer {index} has no available descriptor")]
    BackBufferUnavailable { index: u32 },
    #[error("PresentX target {plane:?} does not match back buffer {back_buffer:?}")]
    BackBufferMismatch {
        plane: BufferDesc,
        back_buffer: BufferDesc,
    },
    #[error("PresentX backend present failed: {0}")]
    Backend(#[source] E),
}

/// Validates and submits an offline PresentX capture.
pub struct PresentX;

impl PresentX {
    /// Validates the plane mapping before calling the backend's present once.
    pub fn submit<B: PresentBackend>(
        packet: &Packet<'_>,
        backend: &mut B,
    ) -> Result<B::Status, SubmitError<B::Error>> {
        // Packet::parse guarantees at least one plane.
        let [plane] = packet.planes else {
            return Err(SubmitError::UnsupportedPlane { index: 1 });
        };
        let target = backend
            .render_target(plane)
            .ok_or(SubmitError::UnverifiedRenderTarget)?;
        let index = backend.back_buffer_index();
        if target.index != index {
            return Err(SubmitError::NotCurrentBackBuffer {
                target_index: target.index,
                current_index: index,
            });
        }
        let back_buffer = backend
            .back_buffer_desc(index)
            .ok_or(SubmitError::BackBufferUnavailable { index })?;
        if target.desc != back_buffer {
            return Err(SubmitError::BackBufferMismatch {
                plane: target.desc,
                back_buffer,
            });
        }
        backend.present().map_err(SubmitError::Backend)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn packet_bytes(planes: &[[u8; 72]]) -> Vec<u8> {
        let mut bytes = Vec::new();
        bytes.extend((planes.len() as u32).to_le_bytes());
        bytes.extend(72u32.to_le_bytes());
        bytes.extend(0x1200u64.to_le_bytes());
        bytes.extend(0x3400u64.to_le_bytes());
        bytes.extend(planes.as_flattened());
        bytes
    }

    #[test]
    fn parses_capture_and_preserves_opaque_arguments() {
        let planes = [[0xa5; 72]];
        let bytes = packet_bytes(&planes);
        let packet = Packet::parse(&bytes).expect("valid capture");

        assert_eq!(packet.planes(), &planes);
        assert_eq!(packet.plane_array_ptr(), 0x1200);
        assert_eq!(packet.parameters_ptr(), 0x3400);
    }

    #[test]
    fn rejects_malformed_captures_by_name() {
        let bytes = packet_bytes(&[[0; 72]]);
        for end in 0..24 {
            assert_eq!(Packet::parse(&bytes[..end]), Err(PacketError::ShortHeader));
        }
        for end in 24..bytes.len() {
            assert_eq!(
                Packet::parse(&bytes[..end]),
                Err(PacketError::ShortPlaneArray)
            );
        }

        for (offset, replacement, error) in [
            (0, 0, PacketError::ZeroPlaneCount),
            (0, u32::MAX, PacketError::OversizedPlaneCount(u32::MAX)),
            (4, 0, PacketError::BadStride(0)),
            (4, 71, PacketError::BadStride(71)),
            (4, 73, PacketError::BadStride(73)),
            (8, 0, PacketError::NullPlaneArray),
        ] {
            let mut altered = bytes.clone();
            altered[offset..offset + 4].copy_from_slice(&replacement.to_le_bytes());
            assert_eq!(Packet::parse(&altered), Err(error));
        }

        let mut trailing = bytes.clone();
        trailing.push(0);
        assert_eq!(Packet::parse(&trailing), Err(PacketError::TrailingBytes));

        let mut no_params = bytes;
        no_params[16..24].fill(0);
        let packet = Packet::parse(&no_params).expect("unused parameters may be null");
        assert_eq!(packet.parameters_ptr(), 0);
    }

    const PRIMARY: [u8; 72] = [0xa5; 72];
    const BUFFER: BufferDesc = BufferDesc {
        width: 1920,
        height: 1080,
        format: 28,
    };

    #[derive(Debug, PartialEq, Eq)]
    enum Call {
        RenderTarget([u8; 72]),
        BackBufferIndex,
        BackBufferDesc(u32),
        Present,
    }

    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    enum Status {
        Presented,
        Occluded,
    }

    #[derive(Clone, Copy, Debug, PartialEq, Eq, Error)]
    #[error("device removed ({0:#010x})")]
    struct DeviceRemoved(i32);

    struct FakeBackend {
        calls: Vec<Call>,
        render_target: RenderTarget,
        back_buffer_desc: Option<BufferDesc>,
        result: Result<Status, DeviceRemoved>,
    }

    impl Default for FakeBackend {
        fn default() -> Self {
            Self {
                calls: Vec::new(),
                render_target: RenderTarget {
                    index: 1,
                    desc: BUFFER,
                },
                back_buffer_desc: Some(BUFFER),
                result: Ok(Status::Presented),
            }
        }
    }

    impl PresentBackend for FakeBackend {
        type Status = Status;
        type Error = DeviceRemoved;

        fn render_target(&mut self, plane: &[u8; PLANE_STRIDE]) -> Option<RenderTarget> {
            self.calls.push(Call::RenderTarget(*plane));
            (*plane == PRIMARY).then_some(self.render_target)
        }

        fn back_buffer_index(&mut self) -> u32 {
            self.calls.push(Call::BackBufferIndex);
            1
        }

        fn back_buffer_desc(&mut self, index: u32) -> Option<BufferDesc> {
            self.calls.push(Call::BackBufferDesc(index));
            self.back_buffer_desc
        }

        fn present(&mut self) -> Result<Self::Status, Self::Error> {
            self.calls.push(Call::Present);
            self.result
        }
    }

    const VALIDATION_CALLS: [Call; 3] = [
        Call::RenderTarget(PRIMARY),
        Call::BackBufferIndex,
        Call::BackBufferDesc(1),
    ];

    fn submit(
        planes: &[[u8; 72]],
        backend: &mut FakeBackend,
    ) -> Result<Status, SubmitError<DeviceRemoved>> {
        let bytes = packet_bytes(planes);
        let packet = Packet::parse(&bytes).expect("structurally valid capture");
        PresentX::submit(&packet, backend)
    }

    #[test]
    fn presents_the_attested_primary_plane_and_preserves_backend_outcomes() {
        let removal = DeviceRemoved(0x887a_0005_u32 as i32);
        for (result, expected) in [
            (Ok(Status::Presented), Ok(Status::Presented)),
            (Ok(Status::Occluded), Ok(Status::Occluded)),
            (Err(removal), Err(SubmitError::Backend(removal))),
        ] {
            let mut backend = FakeBackend {
                result,
                ..FakeBackend::default()
            };
            assert_eq!(submit(&[PRIMARY], &mut backend), expected);
            let [target, index, desc] = VALIDATION_CALLS;
            assert_eq!(backend.calls, [target, index, desc, Call::Present]);
        }
    }

    #[test]
    fn rejects_two_planes_without_calling_the_backend() {
        let mut backend = FakeBackend::default();
        assert_eq!(
            submit(&[PRIMARY, [0x5a; 72]], &mut backend),
            Err(SubmitError::UnsupportedPlane { index: 1 })
        );
        assert!(backend.calls.is_empty());
    }

    #[test]
    fn a_short_plane_array_never_reaches_the_backend() {
        let mut backend = FakeBackend::default();
        let mut bytes = packet_bytes(&[PRIMARY]);
        bytes.truncate(bytes.len() - 1);
        let result = Packet::parse(&bytes).map(|packet| PresentX::submit(&packet, &mut backend));
        assert_eq!(result, Err(PacketError::ShortPlaneArray));
        assert!(backend.calls.is_empty());
    }

    #[test]
    fn rejects_unverified_render_target_without_presenting() {
        let mut backend = FakeBackend::default();
        let unverified = [0x5a; 72];
        assert_eq!(
            submit(&[unverified], &mut backend),
            Err(SubmitError::UnverifiedRenderTarget)
        );
        assert_eq!(backend.calls, [Call::RenderTarget(unverified)]);
    }

    #[test]
    fn rejects_a_different_back_buffer_without_presenting() {
        let mut backend = FakeBackend::default();
        backend.render_target.index = 0;
        assert_eq!(
            submit(&[PRIMARY], &mut backend),
            Err(SubmitError::NotCurrentBackBuffer {
                target_index: 0,
                current_index: 1
            })
        );
        assert_eq!(
            backend.calls,
            [Call::RenderTarget(PRIMARY), Call::BackBufferIndex]
        );
    }

    #[test]
    fn rejects_unavailable_or_mismatched_back_buffer_without_presenting() {
        for desc in [
            None,
            Some(BufferDesc {
                width: 1280,
                ..BUFFER
            }),
            Some(BufferDesc {
                format: 87,
                ..BUFFER
            }),
        ] {
            let mut backend = FakeBackend {
                back_buffer_desc: desc,
                ..FakeBackend::default()
            };
            let expected = match desc {
                None => SubmitError::BackBufferUnavailable { index: 1 },
                Some(back_buffer) => SubmitError::BackBufferMismatch {
                    plane: BUFFER,
                    back_buffer,
                },
            };
            assert_eq!(submit(&[PRIMARY], &mut backend), Err(expected));
            assert_eq!(backend.calls, VALIDATION_CALLS);
        }
    }
}
