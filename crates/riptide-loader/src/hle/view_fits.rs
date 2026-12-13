//! Whether a view description still fits the resource that is current at its
//! console address.
//!
//! A descriptor record names a console VA and a *stored* view description; the
//! resource the resolver finds there now may have been re-placed by a different
//! one. Rebuilding the old description over the new resource is legal only when
//! every field still fits it (`docs/evidence/2026-12-14/2026-12-14-gpu-records-1400-shape-analysis.md`):
//! a view that demands more mips, more slices, a wider format family, a larger
//! buffer or CBV range, or a multisample resource the new resource does not have
//! makes the GPU read outside it.
//!
//! [`view_fits`] is pure: no device, no registry, no locks, so every rule is a
//! unit test. The caller turns a [`Mismatch`] into a null view of the declared
//! kind and counts it; it must never rebuild over an incompatible resource.
//!
//! Rules (one per function in the tests below):
//!
//! 1. format family: a texture view is castable within the resource's family, or
//!    the resource is typeless of it. A buffer view chooses its own format (a
//!    buffer resource carries none), so the rule does not apply to buffers.
//! 2. dimension: buffer/1D/2D/3D view on the matching resource dimension.
//! 3. mips: `MostDetailedMip + MipLevels <= resource.MipLevels`, with
//!    `MipLevels == UINT_MAX` meaning "all remaining".
//! 4. array slices: `FirstArraySlice + ArraySize <= max(1, DepthOrArraySize)`.
//! 5. buffer range: `FirstElement + NumElements * element <= resource size`.
//! 6. CBV range: `offset + size <= resource size`.
//! 7. samples: a multisample view only on a multisample resource, and vice versa.

#![allow(dead_code)] // wired into the record resolver in the same change

/// A texture view's dimension, after the role's own numbering has been read.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum TextureDimension {
    Tex1D,
    Tex1DArray,
    Tex2D,
    Tex2DArray,
    Tex3D,
    Cube,
    CubeArray,
}

/// The shape a view description demands of its resource.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ViewShape {
    /// A buffer view. `element_bytes` is the structure stride, 4 for a raw view,
    /// else the format's size; `first_element_bytes` is the first element's byte
    /// offset into the resource. Zero element bytes means "unknown format": the
    /// range cannot be bounded, so only the dimension is checked.
    Buffer {
        format: u32,
        element_bytes: u64,
        first_element_bytes: u64,
        num_elements: u32,
    },
    /// A texture view.
    Texture {
        format: u32,
        dimension: TextureDimension,
        most_detailed_mip: u32,
        mip_levels: u32,
        first_array_slice: u32,
        array_size: u32,
        multisample: bool,
    },
    /// A constant buffer view: `offset` bytes into the resource, `size` bytes.
    Constant { offset: u64, size: u64 },
}

/// The resource the shape is checked against.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct ResourceShape {
    /// The resource's host (DXGI) format.
    pub(crate) format: u32,
    /// `D3D12_RESOURCE_DIMENSION`: 1 buffer, 2 texture1D, 3 texture2D,
    /// 4 texture3D.
    pub(crate) dimension: u32,
    pub(crate) mip_levels: u32,
    pub(crate) depth_or_array_size: u32,
    pub(crate) sample_count: u32,
    /// Host allocation size in bytes (a buffer's width).
    pub(crate) size_bytes: u64,
}

/// Why a view does not fit the resource current at its address.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Mismatch {
    Format {
        view: u32,
        resource: u32,
    },
    Dimension {
        view: u32,
        resource: u32,
    },
    Mips {
        most_detailed: u32,
        levels: u32,
        available: u32,
    },
    ArraySlices {
        first: u32,
        count: u32,
        available: u32,
    },
    BufferRange {
        end: u64,
        size: u64,
    },
    /// A buffer view whose element size cannot be derived: the range is
    /// unbounded, so the view is refused rather than passed.
    BufferElement {
        format: u32,
    },
    ConstantRange {
        end: u64,
        size: u64,
    },
    SampleCount {
        multisample: bool,
        samples: u32,
    },
}

impl Mismatch {
    /// The class, for the `DESC-RECORD-SHAPE` log and the counter's readers.
    pub(crate) fn class(self) -> &'static str {
        match self {
            Self::Format { .. } => "format",
            Self::Dimension { .. } => "dimension",
            Self::Mips { .. } => "mips",
            Self::ArraySlices { .. } => "array",
            Self::BufferRange { .. } => "buffer-range",
            Self::BufferElement { .. } => "buffer-element",
            Self::ConstantRange { .. } => "cbv-range",
            Self::SampleCount { .. } => "sample-count",
        }
    }
}

/// Whether `view` fits `resource`. The seven rules are in the module docs.
pub(crate) fn view_fits(view: ViewShape, resource: ResourceShape) -> Result<(), Mismatch> {
    let resource_dimension = resource.dimension;
    match view {
        ViewShape::Buffer {
            format,
            element_bytes,
            first_element_bytes,
            num_elements,
        } => {
            // Rule 2: a buffer view on a buffer. A buffer resource carries no
            // format family (`rule 1` does not apply: the view chooses its
            // format), only the byte range does (`rule 5`).
            if resource_dimension != 1 {
                return Err(Mismatch::Dimension {
                    view: 1,
                    resource: resource_dimension,
                });
            }
            if element_bytes == 0 {
                // An element size the format table cannot derive leaves the
                // range unbounded: fail closed, never pass an unchecked read
                // (`docs/evidence/2026-12-14/records-shape-review.md` §2).
                return Err(Mismatch::BufferElement { format });
            }
            let Some(end) = u64::from(num_elements)
                .checked_mul(element_bytes)
                .and_then(|bytes| first_element_bytes.checked_add(bytes))
            else {
                return Err(Mismatch::BufferRange {
                    end: u64::MAX,
                    size: resource.size_bytes,
                });
            };
            if end > resource.size_bytes {
                return Err(Mismatch::BufferRange {
                    end,
                    size: resource.size_bytes,
                });
            }
            let _ = format;
            Ok(())
        }
        ViewShape::Texture {
            format,
            dimension,
            most_detailed_mip,
            mip_levels,
            first_array_slice,
            array_size,
            multisample,
        } => {
            // Rule 2: the view dimension matches the resource dimension.
            let want = match dimension {
                TextureDimension::Tex1D | TextureDimension::Tex1DArray => 2,
                TextureDimension::Tex2D
                | TextureDimension::Tex2DArray
                | TextureDimension::Cube
                | TextureDimension::CubeArray => 3,
                TextureDimension::Tex3D => 4,
            };
            if resource_dimension != want {
                return Err(Mismatch::Dimension {
                    view: want,
                    resource: resource_dimension,
                });
            }
            // Rule 1: the format must be castable within the resource's family.
            if !format_castable(format, resource.format) {
                return Err(Mismatch::Format {
                    view: format,
                    resource: resource.format,
                });
            }
            // Rule 7: a multisample view only on a multisample resource.
            let resource_multisampled = resource.sample_count.max(1) > 1;
            if multisample != resource_multisampled {
                return Err(Mismatch::SampleCount {
                    multisample,
                    samples: resource.sample_count,
                });
            }
            // Rule 3: the mip range fits, `-1` meaning all remaining. The most
            // detailed mip must exist even when the count is "all remaining"
            // (`clamp_srv_mips` refuses `MostDetailedMip` past the last mip).
            let available = resource.mip_levels.max(1);
            let levels = if mip_levels == u32::MAX {
                available.saturating_sub(most_detailed_mip)
            } else {
                mip_levels
            };
            match most_detailed_mip.checked_add(levels) {
                Some(end) if end <= available && most_detailed_mip < available => {}
                _ => {
                    return Err(Mismatch::Mips {
                        most_detailed: most_detailed_mip,
                        levels,
                        available,
                    });
                }
            }
            // Rule 4: the array range fits the resource's slice count, one for
            // a non-array resource.
            let slices = resource.depth_or_array_size.max(1);
            match first_array_slice.checked_add(array_size.max(1)) {
                Some(end) if end <= slices => {}
                _ => {
                    return Err(Mismatch::ArraySlices {
                        first: first_array_slice,
                        count: array_size.max(1),
                        available: slices,
                    });
                }
            }
            Ok(())
        }
        ViewShape::Constant { offset, size } => {
            // Rule 2: a CBV is a buffer view. Rule 6: its range fits.
            if resource_dimension != 1 {
                return Err(Mismatch::Dimension {
                    view: 1,
                    resource: resource_dimension,
                });
            }
            let Some(end) = offset.checked_add(size) else {
                return Err(Mismatch::ConstantRange {
                    end: u64::MAX,
                    size: resource.size_bytes,
                });
            };
            if end > resource.size_bytes {
                return Err(Mismatch::ConstantRange {
                    end,
                    size: resource.size_bytes,
                });
            }
            Ok(())
        }
    }
}

/// Which view API recorded the description: it fixes where the union starts and
/// how the dimension numbers are read.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ShapeRole {
    Srv,
    Uav,
    Rtv,
    Dsv,
}

/// The shape a stored host view description names, or `None` when it has no
/// dimension or format to check (a null or an unknown description).
///
/// The words are the layout the loader keeps: `Format`, `ViewDimension`, then
/// the union. An SRV has `Shader4ComponentMapping` and a padding word before the
/// union, so its union starts at word 4; a UAV/RTV/DSV union starts at word 2.
pub(crate) fn view_shape(role: ShapeRole, words: &[u32]) -> Option<ViewShape> {
    let format = *words.first()?;
    let dimension = *words.get(1)?;
    if format == 0 {
        return None;
    }
    let word = |index: usize| words.get(index).copied().unwrap_or(0);
    let base = match role {
        ShapeRole::Srv => 4,
        ShapeRole::Uav | ShapeRole::Rtv | ShapeRole::Dsv => 2,
    };
    // Buffer: FirstElement is a u64, then the element count, the structure
    // stride and (SRV/UAV only) the flags.
    if dimension == 1 {
        if role == ShapeRole::Dsv {
            return None;
        }
        let first = u64::from(word(base)) | u64::from(word(base + 1)) << 32;
        let num_elements = word(base + 2);
        let stride = word(base + 3);
        // A buffer's flags word is at the end of the SRV/UAV description; a
        // render-target buffer has none.
        let raw = role != ShapeRole::Rtv && word(8) & 1 != 0;
        let element_bytes = if stride != 0 {
            u64::from(stride)
        } else if raw {
            4
        } else {
            typed_format_bytes(format).unwrap_or(0)
        };
        return Some(ViewShape::Buffer {
            format,
            element_bytes,
            first_element_bytes: first.saturating_mul(element_bytes),
            num_elements,
        });
    }
    // The DSV enum has no buffer entry: its TEXTURE1D is 1, where the SRV/RTV
    // enum has BUFFER.
    let texture_dimension = match (role, dimension) {
        (ShapeRole::Dsv, 1) => TextureDimension::Tex1D,
        (ShapeRole::Dsv, 2) => TextureDimension::Tex1DArray,
        (ShapeRole::Dsv, 3) => TextureDimension::Tex2D,
        (ShapeRole::Dsv, 4) => TextureDimension::Tex2DArray,
        (ShapeRole::Dsv, 5) => TextureDimension::Tex2D,
        (ShapeRole::Dsv, 6) => TextureDimension::Tex2DArray,
        (_, 2) => TextureDimension::Tex1D,
        (_, 3) => TextureDimension::Tex1DArray,
        (_, 4) => TextureDimension::Tex2D,
        (_, 5) => TextureDimension::Tex2DArray,
        (_, 6) => TextureDimension::Tex2D,
        (_, 7) => TextureDimension::Tex2DArray,
        (_, 8) => TextureDimension::Tex3D,
        (ShapeRole::Srv, 9) => TextureDimension::Cube,
        (ShapeRole::Srv, 10) => TextureDimension::CubeArray,
        _ => return None,
    };
    // A multisample view names the sample count through its dimension; the
    // resource answers it. A DSV's 5/6 are the multisampled dimensions.
    let multisample = matches!(
        (role, dimension),
        (ShapeRole::Srv, 6 | 7) | (ShapeRole::Rtv, 6 | 7) | (ShapeRole::Dsv, 5 | 6)
    );
    // A render-target/depth view names one mip slice; an SRV/UAV names a range.
    let (most_detailed_mip, mip_levels) = match role {
        ShapeRole::Rtv | ShapeRole::Dsv => {
            let slice = match (role, dimension) {
                // A multisample view carries no mip slice.
                (ShapeRole::Dsv, 5 | 6) => 0,
                (ShapeRole::Rtv, 6 | 7) => 0,
                _ => word(base),
            };
            (slice, 1)
        }
        ShapeRole::Srv => {
            if multisample {
                (0, 1)
            } else {
                (word(base), word(base + 1))
            }
        }
        // A UAV texture view names one mip slice, not a range.
        ShapeRole::Uav => (word(base), 1),
    };
    let (first_array_slice, array_size) = {
        let arrayed = match role {
            ShapeRole::Srv => matches!(dimension, 3 | 5 | 7 | 10),
            ShapeRole::Uav => matches!(dimension, 3 | 5),
            ShapeRole::Rtv => matches!(dimension, 3 | 5 | 7),
            ShapeRole::Dsv => matches!(dimension, 2 | 4 | 6),
        };
        if !arrayed {
            (0, 1)
        } else {
            // An SRV's array fields follow `MostDetailedMip`/`MipLevels`; every
            // other role's follow the single `MipSlice` (and a multisample
            // view's unused word).
            let slice_at = if role == ShapeRole::Srv && !multisample {
                base + 2
            } else {
                base + 1
            };
            let first = word(slice_at);
            let size = word(slice_at + 1);
            if texture_dimension == TextureDimension::CubeArray {
                // A cube array counts cubes; a cube is six slices.
                (first, size.saturating_mul(6))
            } else {
                (first, size)
            }
        }
    };
    Some(ViewShape::Texture {
        format,
        dimension: texture_dimension,
        most_detailed_mip,
        mip_levels,
        first_array_slice,
        array_size,
        multisample,
    })
}

/// The class a format belongs to within its bit layout.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum FormatClass {
    Typeless,
    Float,
    Unorm,
    UnormSrgb,
    Uint,
    Sint,
    Snorm,
    Depth,
    Other,
}

/// The bit layout a format shares with the other members of its DXGI family.
fn format_family(format: u32) -> Option<(u16, FormatClass)> {
    use FormatClass::{Depth, Float, Other, Sint, Snorm, Typeless, Uint, Unorm, UnormSrgb};
    Some(match format {
        1 => (1, Typeless),
        2 => (1, Float),
        3 => (1, Uint),
        4 => (1, Sint),
        5 => (2, Typeless),
        6 => (2, Float),
        7 => (2, Uint),
        8 => (2, Sint),
        9 => (3, Typeless),
        10 => (3, Float),
        11 => (3, Unorm),
        12 => (3, Uint),
        13 => (3, Snorm),
        14 => (4, Typeless),
        15 => (4, Float),
        16 => (4, Uint),
        17 => (4, Sint),
        18 => (5, Typeless),
        19 => (5, Depth),
        20 => (5, Other),
        21 => (5, Other),
        22 => (6, Typeless),
        23 => (6, Unorm),
        24 => (6, Uint),
        25 => (7, Float),
        26 => (8, Typeless),
        27 => (8, Unorm),
        28 => (8, UnormSrgb),
        29 => (8, Uint),
        30 => (8, Snorm),
        31 => (8, Sint),
        32 => (9, Typeless),
        33 => (9, Float),
        34 => (9, Unorm),
        35 => (9, Uint),
        36 => (9, Snorm),
        37 => (9, Sint),
        38 => (10, Typeless),
        39 => (10, Depth),
        40 => (10, Float),
        41 => (10, Uint),
        42 => (10, Sint),
        43 => (11, Typeless),
        44 => (11, Depth),
        45 => (11, Other),
        46 => (11, Other),
        47 => (12, Typeless),
        48 => (12, Unorm),
        49 => (12, Uint),
        50 => (12, Snorm),
        51 => (12, Sint),
        52 => (13, Typeless),
        53 => (13, Float),
        54 => (13, Depth),
        55 => (13, Unorm),
        56 => (13, Uint),
        57 => (13, Snorm),
        58 => (13, Sint),
        59 => (14, Typeless),
        60 => (14, Unorm),
        61 => (14, Uint),
        62 => (14, Snorm),
        63 => (14, Sint),
        64 => (14, Other),
        65 => (15, Other),
        66 | 67 => (16, Unorm),
        68 => (17, Typeless),
        69 => (17, Unorm),
        70 => (17, UnormSrgb),
        71 => (18, Typeless),
        72 => (18, Unorm),
        73 => (18, UnormSrgb),
        74 => (19, Typeless),
        75 => (19, Unorm),
        76 => (19, UnormSrgb),
        77 => (20, Typeless),
        78 => (20, Unorm),
        79 => (20, Snorm),
        80 => (21, Typeless),
        81 => (21, Unorm),
        82 => (21, Snorm),
        83 => (22, Unorm),
        84 => (23, Unorm),
        85 => (24, Unorm),
        86 => (26, Unorm),
        87 => (25, Other),
        88 => (24, Typeless),
        89 => (24, UnormSrgb),
        90 => (26, Typeless),
        91 => (26, UnormSrgb),
        92 => (27, Typeless),
        93 => (27, Float),
        94 => (27, Float),
        95 => (28, Typeless),
        96 => (28, Unorm),
        97 => (28, UnormSrgb),
        _ => return None,
    })
}

/// Whether a texture view of `view` may be created over a resource in
/// `resource`: the same bit layout, and either the layout class or a typeless
/// resource (with the sRGB/unorm pair castable).
fn format_castable(view: u32, resource: u32) -> bool {
    if view == resource {
        return view != 0;
    }
    let (Some((view_family, view_class)), Some((resource_family, resource_class))) =
        (format_family(view), format_family(resource))
    else {
        return false;
    };
    if view_family != resource_family || view_class == FormatClass::Typeless {
        return false;
    }
    if resource_class == FormatClass::Typeless {
        return true;
    }
    // A depth resource is viewed through its plane of the same bits (D32_FLOAT
    // read as R32_FLOAT, D24_UNORM_S8 read through its X8 plane): the bit layout
    // is the family's, so no read leaves the resource.
    if resource_class == FormatClass::Depth {
        return true;
    }
    view_class == resource_class
        || matches!(
            (view_class, resource_class),
            (
                FormatClass::Unorm | FormatClass::UnormSrgb,
                FormatClass::Unorm | FormatClass::UnormSrgb
            )
        )
}

/// Bytes per element of a typed buffer format; `None` when the format cannot be
/// a typed buffer view (BC, video, unknown).
pub(crate) fn typed_format_bytes(format: u32) -> Option<u64> {
    Some(match format {
        // R32G32B32A32
        1..=4 => 16,
        // R32G32B32
        5..=8 => 12,
        // R16G16B16A16, R32G32, R32G8X24
        9..=22 => 8,
        // R10G10B10A2, R11G11B10, R8G8B8A8, R16G16, R32, B8G8/G8B8
        23..=45 => 4,
        // R8G8
        48..=52 => 2,
        // R16/D16
        53..=59 => 2,
        // R8/A8
        60..=65 => 1,
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::{
        Mismatch, ResourceShape, ShapeRole, TextureDimension, ViewShape, format_castable,
        typed_format_bytes, view_fits, view_shape,
    };

    fn texture(format: u32) -> ResourceShape {
        ResourceShape {
            format,
            dimension: 3,
            mip_levels: 4,
            depth_or_array_size: 6,
            sample_count: 1,
            size_bytes: 4096,
        }
    }

    fn texture_view(format: u32) -> ViewShape {
        ViewShape::Texture {
            format,
            dimension: TextureDimension::Tex2DArray,
            most_detailed_mip: 0,
            mip_levels: 1,
            first_array_slice: 0,
            array_size: 1,
            multisample: false,
        }
    }

    /// Rule 1: a texture view must be castable within the resource's format
    /// family, or the resource is typeless of that family.
    #[test]
    fn rule_one_refuses_a_view_of_another_format_family() {
        // R8G8B8A8_UNORM over R32G32B32A32_FLOAT: the id=38 shape.
        let mismatch = view_fits(texture_view(28), texture(2)).expect_err("another family");
        assert_eq!(mismatch.class(), "format");
        assert_eq!(
            mismatch,
            Mismatch::Format {
                view: 28,
                resource: 2
            }
        );
        // The same family is accepted, and a typeless resource accepts its members.
        assert_eq!(view_fits(texture_view(28), texture(27)), Ok(()));
        assert_eq!(view_fits(texture_view(28), texture(26)), Ok(()));
        // Only the sRGB/unorm pair is castable across classes.
        assert!(
            view_fits(texture_view(29), texture(27)).is_err(),
            "uint over unorm"
        );
        assert_eq!(format_castable(28, 27), true);
        assert!(!format_castable(28, 2));
        // A depth resource is read through its plane of the same bits.
        assert_eq!(view_fits(texture_view(40), texture(39)), Ok(()));
        assert_eq!(view_fits(texture_view(45), texture(44)), Ok(()));
    }

    /// Rule 2: a buffer view on a buffer, a texture dimension on the matching
    /// resource dimension.
    #[test]
    fn rule_two_refuses_a_view_of_another_dimension() {
        let buffer = ResourceShape {
            format: 0,
            dimension: 1,
            mip_levels: 1,
            depth_or_array_size: 1,
            sample_count: 1,
            size_bytes: 2048,
        };
        let mismatch = view_fits(texture_view(28), buffer).expect_err("a 2D view on a buffer");
        assert_eq!(mismatch.class(), "dimension");
        let view = ViewShape::Buffer {
            format: 39,
            element_bytes: 4,
            first_element_bytes: 0,
            num_elements: 4,
        };
        assert_eq!(view_fits(view, buffer), Ok(()));
        let three_d = ViewShape::Texture {
            format: 28,
            dimension: TextureDimension::Tex3D,
            most_detailed_mip: 0,
            mip_levels: 1,
            first_array_slice: 0,
            array_size: 1,
            multisample: false,
        };
        // A 2D resource cannot host a 3D view.
        assert!(view_fits(three_d, texture(28)).is_err());
    }

    /// Rule 3: `MostDetailedMip + MipLevels <= resource mips`, with `UINT_MAX`
    /// meaning "all remaining".
    #[test]
    fn rule_three_refuses_a_mip_range_past_the_resource() {
        let resource = texture(28);
        let mut view = texture_view(28);
        if let ViewShape::Texture {
            most_detailed_mip,
            mip_levels,
            ..
        } = &mut view
        {
            *most_detailed_mip = 2;
            *mip_levels = 3;
        }
        let mismatch = view_fits(view, resource).expect_err("2 + 3 > 4 mips");
        assert_eq!(mismatch.class(), "mips");
        assert_eq!(
            mismatch,
            Mismatch::Mips {
                most_detailed: 2,
                levels: 3,
                available: 4
            }
        );
        if let ViewShape::Texture { mip_levels, .. } = &mut view {
            *mip_levels = u32::MAX;
        }
        assert_eq!(view_fits(view, resource), Ok(()), "all remaining");
        if let ViewShape::Texture {
            most_detailed_mip, ..
        } = &mut view
        {
            *most_detailed_mip = 4;
        }
        assert!(view_fits(view, resource).is_err(), "past the last mip");
    }

    /// Rule 4: `FirstArraySlice + ArraySize <= array size`.
    #[test]
    fn rule_four_refuses_an_array_range_past_the_resource() {
        let mut view = texture_view(28);
        if let ViewShape::Texture {
            first_array_slice,
            array_size,
            ..
        } = &mut view
        {
            *first_array_slice = 4;
            *array_size = 3;
        }
        let mismatch = view_fits(view, texture(28)).expect_err("4 + 3 > 6 slices");
        assert_eq!(mismatch.class(), "array");
        assert_eq!(
            view_fits(view, texture(28)).unwrap_err(),
            Mismatch::ArraySlices {
                first: 4,
                count: 3,
                available: 6
            }
        );
        if let ViewShape::Texture {
            first_array_slice,
            array_size,
            ..
        } = &mut view
        {
            *first_array_slice = 3;
            *array_size = 3;
        }
        assert_eq!(
            view_fits(view, texture(28)),
            Ok(()),
            "the last three slices"
        );
        // A non-array resource has one slice.
        let mut single = texture(28);
        single.depth_or_array_size = 1;
        if let ViewShape::Texture {
            first_array_slice,
            array_size,
            ..
        } = &mut view
        {
            *first_array_slice = 0;
            *array_size = 2;
        }
        assert!(view_fits(view, single).is_err());
    }

    /// Rule 5: `FirstElement + NumElements * element <= resource size`.
    #[test]
    fn rule_five_refuses_a_buffer_range_past_the_resource() {
        let buffer = ResourceShape {
            format: 0,
            dimension: 1,
            mip_levels: 1,
            depth_or_array_size: 1,
            sample_count: 1,
            size_bytes: 1024,
        };
        let view = ViewShape::Buffer {
            format: 41,
            element_bytes: 4,
            first_element_bytes: 0,
            num_elements: 300,
        };
        let mismatch = view_fits(view, buffer).expect_err("300 * 4 > 1024");
        assert_eq!(mismatch.class(), "buffer-range");
        assert_eq!(
            mismatch,
            Mismatch::BufferRange {
                end: 1200,
                size: 1024
            }
        );
        let fits = ViewShape::Buffer {
            format: 41,
            element_bytes: 4,
            first_element_bytes: 0,
            num_elements: 256,
        };
        assert_eq!(view_fits(fits, buffer), Ok(()));
        let offset = ViewShape::Buffer {
            format: 41,
            element_bytes: 4,
            first_element_bytes: 512,
            num_elements: 128,
        };
        assert_eq!(view_fits(offset, buffer), Ok(()), "512 + 128 * 4 = 1024");
    }

    /// Rule 5 must fail **closed**: an element size that cannot be derived for
    /// the view's format leaves the range unbounded, so the view is refused
    /// (`docs/evidence/2026-12-14/records-shape-review.md` §2, "rule 5 fails
    /// open").
    #[test]
    fn rule_five_refuses_a_buffer_whose_element_size_is_unknown() {
        let buffer = ResourceShape {
            format: 0,
            dimension: 1,
            mip_levels: 1,
            depth_or_array_size: 1,
            sample_count: 1,
            size_bytes: 1024,
        };
        let unknown = ViewShape::Buffer {
            // R8G8_TYPELESS (47): not a typed buffer view format, so no element
            // size exists and the range cannot be bounded.
            format: 47,
            element_bytes: 0,
            first_element_bytes: 0,
            num_elements: 4,
        };
        let mismatch = view_fits(unknown, buffer).expect_err("an unbounded range is refused");
        assert_eq!(mismatch.class(), "buffer-element");
        assert_eq!(mismatch, Mismatch::BufferElement { format: 47 });
        // The size is derived where the format table knows it.
        assert_eq!(typed_format_bytes(41), Some(4));
        assert_eq!(typed_format_bytes(11), Some(8));
        assert_eq!(typed_format_bytes(47), None);
    }

    /// An RTV's multisampled dimensions are `TEXTURE2DMS` (6) and
    /// `TEXTURE2DMSARRAY` (7) — `D3D12_RTV_DIMENSION` in `d3d12.h` — so an MS
    /// target view over a multisampled resource must pass rule 7
    /// (`docs/evidence/2026-12-14/records-shape-review.md` §2, "an MSAA RTV is
    /// always refused").
    #[test]
    fn a_multisampled_rtv_over_a_multisampled_resource_fits() {
        let words = [28u32, 7, 0, 2, 4]; // formats/dim present; MSARRAY fields
        let shape = view_shape(ShapeRole::Rtv, &words).expect("an RTV shape");
        match shape {
            ViewShape::Texture {
                dimension,
                multisample,
                first_array_slice,
                array_size,
                ..
            } => {
                assert_eq!(dimension, TextureDimension::Tex2DArray);
                assert!(multisample, "TEXTURE2DMSARRAY is a multisampled view");
                assert_eq!((first_array_slice, array_size), (2, 4));
            }
            other => panic!("a texture shape: {other:?}"),
        }
        let mut ms = texture(28);
        ms.sample_count = 4;
        assert_eq!(view_fits(shape, ms), Ok(()), "an MS RTV on an MS target");
        // And the single-sample form still refuses the MS resource.
        let single = view_shape(ShapeRole::Rtv, &[28, 4, 0, 0]).expect("an RTV shape");
        assert!(view_fits(single, ms).is_err());
    }

    /// Rule 6: `offset + size <= resource size`.
    #[test]
    fn rule_six_refuses_a_cbv_range_past_the_resource() {
        let buffer = ResourceShape {
            format: 0,
            dimension: 1,
            mip_levels: 1,
            depth_or_array_size: 1,
            sample_count: 1,
            size_bytes: 1024,
        };
        let view = ViewShape::Constant {
            offset: 256,
            size: 1024,
        };
        let mismatch = view_fits(view, buffer).expect_err("256 + 1024 > 1024");
        assert_eq!(mismatch.class(), "cbv-range");
        assert_eq!(
            mismatch,
            Mismatch::ConstantRange {
                end: 1280,
                size: 1024
            }
        );
        let fits = ViewShape::Constant {
            offset: 0,
            size: 1024,
        };
        assert_eq!(view_fits(fits, buffer), Ok(()));
    }

    /// Rule 7: a multisample view only on a multisample resource, and vice
    /// versa.
    #[test]
    fn rule_seven_refuses_a_multisample_view_on_a_single_sample_resource() {
        let mut view = texture_view(28);
        if let ViewShape::Texture { multisample, .. } = &mut view {
            *multisample = true;
        }
        let mismatch = view_fits(view, texture(28)).expect_err("MS view on 1 sample");
        assert_eq!(mismatch.class(), "sample-count");
        let mut ms = texture(28);
        ms.sample_count = 4;
        assert_eq!(view_fits(view, ms), Ok(()));
        if let ViewShape::Texture { multisample, .. } = &mut view {
            *multisample = false;
        }
        assert!(
            view_fits(view, ms).is_err(),
            "a non-MS view on a multisample resource reads only one sample"
        );
    }

    /// A buffer view's range is read from the layout the record stored: SRV/UAV
    /// put the union after the mapping word (word 4), and the element is the
    /// structure stride or the format's size.
    #[test]
    fn a_buffer_view_decodes_its_byte_range() {
        // SRV: format, dimension, mapping, pad, FirstElement(2), count, stride,
        // flags.
        let srv = [41u32, 1, 0, 0, 16, 0, 32, 0, 0];
        assert_eq!(
            view_shape(ShapeRole::Srv, &srv),
            Some(ViewShape::Buffer {
                format: 41,
                element_bytes: 4,
                first_element_bytes: 64,
                num_elements: 32,
            })
        );
        // A raw view is four bytes an element whatever its format says.
        let raw = [39u32, 1, 0, 0, 0, 0, 8, 0, 1];
        assert_eq!(
            view_shape(ShapeRole::Srv, &raw),
            Some(ViewShape::Buffer {
                format: 39,
                element_bytes: 4,
                first_element_bytes: 0,
                num_elements: 8,
            })
        );
        // UAV: the union is at word 2 (no mapping word).
        let uav = [41u32, 1, 4, 0, 16, 0, 0, 0, 0];
        assert_eq!(
            view_shape(ShapeRole::Uav, &uav),
            Some(ViewShape::Buffer {
                format: 41,
                element_bytes: 4,
                first_element_bytes: 16,
                num_elements: 16,
            })
        );
    }

    /// A texture view's mips and slices are read per role: the SRV union starts
    /// at word 4, the UAV/RTV/DSV union at word 2, and the DSV dimension
    /// numbering has no buffer entry.
    #[test]
    fn a_texture_view_decodes_its_mips_and_slices_per_role() {
        // SRV TEXTURE2DARRAY: most 1, mips 2, first 3, size 4.
        let srv = [28u32, 5, 0, 0, 1, 2, 3, 4, 0, 0];
        assert_eq!(
            view_shape(ShapeRole::Srv, &srv),
            Some(ViewShape::Texture {
                format: 28,
                dimension: TextureDimension::Tex2DArray,
                most_detailed_mip: 1,
                mip_levels: 2,
                first_array_slice: 3,
                array_size: 4,
                multisample: false,
            })
        );
        // SRV TEXTURECUBEARRAY: first face 6, two cubes -> twelve slices.
        let cube = [28u32, 10, 0, 0, 0, 1, 6, 2, 0, 0];
        assert_eq!(
            view_shape(ShapeRole::Srv, &cube),
            Some(ViewShape::Texture {
                format: 28,
                dimension: TextureDimension::CubeArray,
                most_detailed_mip: 0,
                mip_levels: 1,
                first_array_slice: 6,
                array_size: 12,
                multisample: false,
            })
        );
        // SRV TEXTURE2DMSARRAY: the two fields after the unused word.
        let ms = [28u32, 7, 0, 0, 0, 2, 4, 0, 0, 0];
        assert_eq!(
            view_shape(ShapeRole::Srv, &ms),
            Some(ViewShape::Texture {
                format: 28,
                dimension: TextureDimension::Tex2DArray,
                most_detailed_mip: 0,
                mip_levels: 1,
                first_array_slice: 2,
                array_size: 4,
                multisample: true,
            })
        );
        // RTV TEXTURE2DARRAY: mip slice 1, first 2, size 3 (union at word 2).
        let rtv = [28u32, 5, 1, 2, 3, 0];
        assert_eq!(
            view_shape(ShapeRole::Rtv, &rtv),
            Some(ViewShape::Texture {
                format: 28,
                dimension: TextureDimension::Tex2DArray,
                most_detailed_mip: 1,
                mip_levels: 1,
                first_array_slice: 2,
                array_size: 3,
                multisample: false,
            })
        );
        // DSV TEXTURE2DARRAY is dimension 4, not 5 (the DSV enum has no buffer).
        let dsv = [39u32, 4, 0, 0, 1];
        assert_eq!(
            view_shape(ShapeRole::Dsv, &dsv),
            Some(ViewShape::Texture {
                format: 39,
                dimension: TextureDimension::Tex2DArray,
                most_detailed_mip: 0,
                mip_levels: 1,
                first_array_slice: 0,
                array_size: 1,
                multisample: false,
            })
        );
        // An unknown dimension or a null format has no shape to check.
        assert_eq!(view_shape(ShapeRole::Srv, &[28u32, 0, 0, 0]), None);
        assert_eq!(
            view_shape(ShapeRole::Srv, &[0u32, 5, 0, 0, 0, 1, 0, 1]),
            None
        );
    }
}
