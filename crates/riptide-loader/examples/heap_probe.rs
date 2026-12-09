//! Which D3D12 heap/resource combinations this adapter actually accepts.
//!
//! A standalone probe: its own device on the default hardware adapter, no
//! title, no loader state, no game data. It answers one question the L0
//! placement needs and no log can settle — whether a custom heap (and which
//! CPU page property) can hold a buffer or a BC texture on this machine.
//!
//! ```text
//! cargo run --release -p riptide-loader --example heap_probe
//! ```
//!
//! Each combination prints one line:
//! `PROBE kind=.. heap=.. cpu=.. pool=.. state=.. layout=.. hr=..`
//! A zero `hr` is the only value that says the combination works.

use windows::Win32::Graphics::Direct3D::D3D_FEATURE_LEVEL_11_0;
use windows::Win32::Graphics::Direct3D12::*;
use windows::Win32::Graphics::Dxgi::Common::{
    DXGI_FORMAT, DXGI_FORMAT_BC1_UNORM, DXGI_FORMAT_BC7_UNORM, DXGI_FORMAT_R8G8B8A8_UNORM,
    DXGI_FORMAT_UNKNOWN, DXGI_SAMPLE_DESC,
};

/// One resource shape: a plain buffer, or a texture with mips.
struct Kind {
    name: &'static str,
    desc: D3D12_RESOURCE_DESC,
}

fn buffer_kind() -> Kind {
    Kind {
        name: "buf128k",
        desc: D3D12_RESOURCE_DESC {
            Dimension: D3D12_RESOURCE_DIMENSION_BUFFER,
            Alignment: 0,
            Width: 128 * 1024,
            Height: 1,
            DepthOrArraySize: 1,
            MipLevels: 1,
            Format: DXGI_FORMAT_UNKNOWN,
            SampleDesc: DXGI_SAMPLE_DESC {
                Count: 1,
                Quality: 0,
            },
            Layout: D3D12_TEXTURE_LAYOUT_ROW_MAJOR,
            Flags: D3D12_RESOURCE_FLAG_NONE,
        },
    }
}

fn texture_kind(
    name: &'static str,
    width: u64,
    mips: u16,
    format: DXGI_FORMAT,
    layout: D3D12_TEXTURE_LAYOUT,
) -> Kind {
    Kind {
        name,
        desc: D3D12_RESOURCE_DESC {
            Dimension: D3D12_RESOURCE_DIMENSION_TEXTURE2D,
            Alignment: 0,
            Width: width,
            Height: width as u32,
            DepthOrArraySize: 1,
            MipLevels: mips,
            Format: format,
            SampleDesc: DXGI_SAMPLE_DESC {
                Count: 1,
                Quality: 0,
            },
            Layout: layout,
            Flags: D3D12_RESOURCE_FLAG_NONE,
        },
    }
}

/// One heap description under test.
struct Heap {
    name: &'static str,
    properties: D3D12_HEAP_PROPERTIES,
}

fn heaps() -> Vec<Heap> {
    let node = |heap_type: D3D12_HEAP_TYPE,
                cpu_page_property: D3D12_CPU_PAGE_PROPERTY,
                memory_pool_preference: D3D12_MEMORY_POOL| D3D12_HEAP_PROPERTIES {
        Type: heap_type,
        CPUPageProperty: cpu_page_property,
        MemoryPoolPreference: memory_pool_preference,
        CreationNodeMask: 1,
        VisibleNodeMask: 1,
    };
    vec![
        Heap {
            name: "default",
            properties: node(
                D3D12_HEAP_TYPE_DEFAULT,
                D3D12_CPU_PAGE_PROPERTY_UNKNOWN,
                D3D12_MEMORY_POOL_UNKNOWN,
            ),
        },
        Heap {
            name: "upload",
            properties: node(
                D3D12_HEAP_TYPE_UPLOAD,
                D3D12_CPU_PAGE_PROPERTY_UNKNOWN,
                D3D12_MEMORY_POOL_UNKNOWN,
            ),
        },
        Heap {
            name: "custom_wb",
            properties: node(
                D3D12_HEAP_TYPE_CUSTOM,
                D3D12_CPU_PAGE_PROPERTY_WRITE_BACK,
                D3D12_MEMORY_POOL_L0,
            ),
        },
        Heap {
            name: "custom_wc",
            properties: node(
                D3D12_HEAP_TYPE_CUSTOM,
                D3D12_CPU_PAGE_PROPERTY_WRITE_COMBINE,
                D3D12_MEMORY_POOL_L0,
            ),
        },
        Heap {
            name: "custom_na",
            properties: node(
                D3D12_HEAP_TYPE_CUSTOM,
                D3D12_CPU_PAGE_PROPERTY_NOT_AVAILABLE,
                D3D12_MEMORY_POOL_L0,
            ),
        },
        // The loader's words as they stand today: `memory_pool_preference: 0`
        // is D3D12_MEMORY_POOL_UNKNOWN, not L0. This row is the control that
        // must reproduce the loader's E_INVALIDARG.
        Heap {
            name: "custom_na_pool_unknown",
            properties: node(
                D3D12_HEAP_TYPE_CUSTOM,
                D3D12_CPU_PAGE_PROPERTY_NOT_AVAILABLE,
                D3D12_MEMORY_POOL_UNKNOWN,
            ),
        },
    ]
}

fn state_name(state: D3D12_RESOURCE_STATES) -> &'static str {
    match state {
        D3D12_RESOURCE_STATE_COPY_DEST => "copy_dest",
        D3D12_RESOURCE_STATE_GENERIC_READ => "generic_read",
        _ => "common",
    }
}

fn layout_name(layout: D3D12_TEXTURE_LAYOUT) -> &'static str {
    if layout == D3D12_TEXTURE_LAYOUT_ROW_MAJOR {
        "row_major"
    } else {
        "unknown"
    }
}

fn cpu_name(heap: &Heap) -> &'static str {
    match heap.properties.CPUPageProperty {
        D3D12_CPU_PAGE_PROPERTY_WRITE_BACK => "write_back",
        D3D12_CPU_PAGE_PROPERTY_WRITE_COMBINE => "write_combine",
        D3D12_CPU_PAGE_PROPERTY_NOT_AVAILABLE => "not_available",
        _ => "unknown",
    }
}

/// One create, printed as one PROBE line, the resource dropped at once.
fn probe(device: &ID3D12Device, kind: &Kind, heap: &Heap, state: D3D12_RESOURCE_STATES) {
    let mut resource: Option<ID3D12Resource> = None;
    // SAFETY: a live device, a fully initialised heap description and resource
    // description, no clear value (none of these resources is a target), and
    // an out slot the call fills with the created resource.
    let result = unsafe {
        device.CreateCommittedResource(
            &heap.properties,
            D3D12_HEAP_FLAG_NONE,
            &kind.desc,
            state,
            None,
            &mut resource,
        )
    };
    let hr = match result {
        Ok(()) => "0x0".to_owned(),
        Err(error) => format!("{:#x}", error.code().0),
    };
    println!(
        "PROBE kind={} heap={} cpu={} pool={} state={} layout={} hr={}",
        kind.name,
        heap.name,
        cpu_name(heap),
        heap.properties.MemoryPoolPreference.0,
        state_name(state),
        layout_name(kind.desc.Layout),
        hr
    );
}

fn feature_options(device: &ID3D12Device) {
    let mut architecture = D3D12_FEATURE_DATA_ARCHITECTURE::default();
    // SAFETY: the feature and its matching data struct, sized by the type.
    let architecture_hr = unsafe {
        device.CheckFeatureSupport(
            D3D12_FEATURE_ARCHITECTURE,
            std::ptr::from_mut(&mut architecture).cast(),
            std::mem::size_of::<D3D12_FEATURE_DATA_ARCHITECTURE>() as u32,
        )
    };
    println!(
        "PROBE-FEATURE architecture hr={:#x} uma={} cache_coherent_uma={} tile_based={}",
        architecture_hr.map_or_else(|error| error.code().0, |()| 0),
        architecture.UMA.as_bool(),
        architecture.CacheCoherentUMA.as_bool(),
        architecture.TileBasedRenderer.as_bool()
    );

    let mut options = D3D12_FEATURE_DATA_D3D12_OPTIONS::default();
    // SAFETY: the feature and its matching data struct, sized by the type.
    let options_hr = unsafe {
        device.CheckFeatureSupport(
            D3D12_FEATURE_D3D12_OPTIONS,
            std::ptr::from_mut(&mut options).cast(),
            std::mem::size_of::<D3D12_FEATURE_DATA_D3D12_OPTIONS>() as u32,
        )
    };
    println!(
        "PROBE-FEATURE options hr={:#x} cross_adapter_row_major_texture={} resource_heap_tier={} tiled_resources_tier={}",
        options_hr.map_or_else(|error| error.code().0, |()| 0),
        options.CrossAdapterRowMajorTextureSupported.as_bool(),
        options.ResourceHeapTier.0,
        options.TiledResourcesTier.0
    );
}

fn main() -> windows::core::Result<()> {
    let mut device: Option<ID3D12Device> = None;
    // SAFETY: no adapter named, so D3D12CreateDevice picks the default hardware
    // adapter; the out slot receives the device on success.
    unsafe { D3D12CreateDevice(None, D3D_FEATURE_LEVEL_11_0, &mut device)? };
    let device = device.expect("D3D12CreateDevice returned no device");
    feature_options(&device);

    let heaps = heaps();
    let states = [D3D12_RESOURCE_STATE_COMMON, D3D12_RESOURCE_STATE_COPY_DEST];
    for kind in [
        buffer_kind(),
        texture_kind(
            "bc1_2048_m12",
            2048,
            12,
            DXGI_FORMAT_BC1_UNORM,
            D3D12_TEXTURE_LAYOUT_UNKNOWN,
        ),
        texture_kind(
            "bc7_1024_m11",
            1024,
            11,
            DXGI_FORMAT_BC7_UNORM,
            D3D12_TEXTURE_LAYOUT_UNKNOWN,
        ),
        texture_kind(
            "rgba8_512_m1",
            512,
            1,
            DXGI_FORMAT_R8G8B8A8_UNORM,
            D3D12_TEXTURE_LAYOUT_UNKNOWN,
        ),
    ] {
        for heap in &heaps {
            for state in states {
                probe(&device, &kind, heap, state);
            }
            // An UPLOAD heap has one legal initial state; it is the harness's
            // positive control and must read hr=0x0.
            if heap.name == "upload" {
                probe(&device, &kind, heap, D3D12_RESOURCE_STATE_GENERIC_READ);
            }
        }
    }

    // The layout question: the same textures as ROW_MAJOR. Only the custom
    // heaps are worth asking, since DEFAULT is the working control.
    for kind in [
        texture_kind(
            "bc1_2048_m12",
            2048,
            12,
            DXGI_FORMAT_BC1_UNORM,
            D3D12_TEXTURE_LAYOUT_ROW_MAJOR,
        ),
        texture_kind(
            "bc7_1024_m11",
            1024,
            11,
            DXGI_FORMAT_BC7_UNORM,
            D3D12_TEXTURE_LAYOUT_ROW_MAJOR,
        ),
        texture_kind(
            "rgba8_512_m1",
            512,
            1,
            DXGI_FORMAT_R8G8B8A8_UNORM,
            D3D12_TEXTURE_LAYOUT_ROW_MAJOR,
        ),
    ] {
        for heap in heaps.iter().filter(|heap| heap.name.starts_with("custom")) {
            probe(&device, &kind, heap, D3D12_RESOURCE_STATE_COMMON);
        }
    }

    // Which device the loader's calls actually land on: a custom heap can be
    // legal on one adapter and not another (a software adapter rejects it), so
    // every adapter is asked the two questions that matter.
    adapters();

    // The loader's own call shape: its `HeapProperties` and `ResourceDesc`
    // bytes, through the same vtable slot. If this fails while the typed call
    // above succeeds, the fault is in the loader's struct, not the driver.
    Ok(())
}
/// Every adapter, its own device, and what its driver answers about custom
/// heaps.
fn adapters() {
    use windows::Win32::Graphics::Dxgi::{CreateDXGIFactory1, IDXGIFactory1};

    // SAFETY: no arguments; the factory comes back through the out slot.
    let Ok(factory) = (unsafe { CreateDXGIFactory1::<IDXGIFactory1>() }) else {
        println!("PROBE-ADAPTER enumerate failed");
        return;
    };
    let mut index = 0;
    while let Ok(adapter) = unsafe { factory.EnumAdapters1(index) } {
        index += 1;
        let desc = unsafe { adapter.GetDesc1() }.unwrap_or_default();
        let name = String::from_utf16_lossy(
            &desc.Description[..desc
                .Description
                .iter()
                .position(|&unit| unit == 0)
                .unwrap_or(desc.Description.len())],
        );
        let mut device: Option<ID3D12Device> = None;
        // SAFETY: a live adapter, no feature-level floor beyond 11_0, and an
        // out slot for the device.
        let created = unsafe {
            windows::core::Interface::cast::<windows::core::IUnknown>(&adapter).and_then(
                |unknown| D3D12CreateDevice(Some(&unknown), D3D_FEATURE_LEVEL_11_0, &mut device),
            )
        };
        let Ok(()) = created else {
            println!("PROBE-ADAPTER index={index} name={name:?} device=refused");
            continue;
        };
        let Some(device) = device else {
            println!("PROBE-ADAPTER index={index} name={name:?} device=none");
            continue;
        };
        let custom = unsafe { device.GetCustomHeapProperties(1, D3D12_HEAP_TYPE_CUSTOM) };
        let heap = Heap {
            name: "custom_na",
            properties: D3D12_HEAP_PROPERTIES {
                Type: D3D12_HEAP_TYPE_CUSTOM,
                CPUPageProperty: D3D12_CPU_PAGE_PROPERTY_NOT_AVAILABLE,
                MemoryPoolPreference: D3D12_MEMORY_POOL_L0,
                CreationNodeMask: 1,
                VisibleNodeMask: 1,
            },
        };
        let buffer = buffer_kind();
        let texture = texture_kind(
            "bc7_1024_m11",
            1024,
            11,
            DXGI_FORMAT_BC7_UNORM,
            D3D12_TEXTURE_LAYOUT_UNKNOWN,
        );
        println!(
            "PROBE-ADAPTER index={index} name={name:?} vram_mb={} driver_custom_heap=(type={} cpu={} pool={})",
            desc.DedicatedVideoMemory / (1024 * 1024),
            custom.Type.0,
            custom.CPUPageProperty.0,
            custom.MemoryPoolPreference.0
        );
        probe(&device, &buffer, &heap, D3D12_RESOURCE_STATE_COMMON);
        probe(&device, &texture, &heap, D3D12_RESOURCE_STATE_COMMON);
    }
    if index == 0 {
        println!("PROBE-ADAPTER none enumerated");
    }
}
