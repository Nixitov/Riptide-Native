//! Fresh-device bisect of the run-224 depth-UAV host rejection (#448, claim #732).
//!
//! Run 224 created the console depth-53 resource as `D32_FLOAT` with
//! `ALLOW_DEPTH_STENCIL`, then asked the host for a UAV with view format `0x38`
//! (`R16_UNORM`), `D3D12_UAV_DIMENSION_TEXTURE2DARRAY` (5) and array size 6.
//! The host removed the device with `0x887A0001` before writing the descriptor.
//!
//! This probe replays that exact shape on a fresh device and adds two controls:
//! a colour resource with the same UAV view shape, and the same depth resource
//! without the view. Synthetic resources only; no title, game data or capture.
//!
//! `CreateUnorderedAccessView` returns `void`, so the host result is the
//! `GetDeviceRemovedReason` HRESULT immediately after the call, plus a valid
//! resource creation as the survival check.
//!
//! The test is `#[ignore]` because it needs a real D3D12 GPU.

#![cfg(windows)]

use windows::Win32::Graphics::Direct3D::D3D_FEATURE_LEVEL_12_0;
use windows::Win32::Graphics::Direct3D12::*;
use windows::Win32::Graphics::Dxgi::Common::{
    DXGI_FORMAT, DXGI_FORMAT_D32_FLOAT, DXGI_FORMAT_R16_UNORM, DXGI_FORMAT_R32_FLOAT,
    DXGI_FORMAT_UNKNOWN, DXGI_SAMPLE_DESC,
};
use windows::Win32::Graphics::Dxgi::{
    CreateDXGIFactory2, DXGI_ADAPTER_FLAG_SOFTWARE, DXGI_CREATE_FACTORY_FLAGS, IDXGIAdapter1,
    IDXGIFactory4,
};
use windows::core::{IUnknown, Result as WinResult};

const WIDTH: u64 = 768;
const HEIGHT: u32 = 768;
const ARRAY_SIZE: u16 = 6;

// The recorded run-224 host shape:
// console resource format 53 -> host D32_FLOAT (0x28) + ALLOW_DEPTH_STENCIL (0x2);
// UAV view format 0x38 (R16_UNORM), dimension 5 (TEXTURE2DARRAY), array size 6.
const RECORDED_VIEW_FORMAT: DXGI_FORMAT = DXGI_FORMAT_R16_UNORM;
const RECORDED_VIEW_DIMENSION: D3D12_UAV_DIMENSION = D3D12_UAV_DIMENSION_TEXTURE2DARRAY;
const DEPTH_UAV_FLAGS: D3D12_RESOURCE_FLAGS = D3D12_RESOURCE_FLAGS(
    D3D12_RESOURCE_FLAG_ALLOW_DEPTH_STENCIL.0 | D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS.0,
);

struct CaseResult {
    case: &'static str,
    resource: String,
    resource_ok: bool,
    view: String,
    view_attempted: bool,
    reason: String,
    reason_ok: bool,
    survival: String,
    survived: bool,
}

fn hr_text(result: &WinResult<()>) -> String {
    match result {
        Ok(()) => "0x00000000 (S_OK)".to_owned(),
        Err(error) => format!("0x{:08X}", error.code().0 as u32),
    }
}

fn adapter_info(device: &ID3D12Device) -> (String, bool) {
    let luid = unsafe { device.GetAdapterLuid() };
    let factory: IDXGIFactory4 =
        unsafe { CreateDXGIFactory2(DXGI_CREATE_FACTORY_FLAGS(0)) }.expect("CreateDXGIFactory2");
    let adapter: IDXGIAdapter1 =
        unsafe { factory.EnumAdapterByLuid(luid) }.expect("EnumAdapterByLuid");
    let desc = unsafe { adapter.GetDesc1() }.expect("GetDesc1");
    let end = desc
        .Description
        .iter()
        .position(|&unit| unit == 0)
        .unwrap_or(desc.Description.len());
    let name = String::from_utf16_lossy(&desc.Description[..end]);
    let software = desc.Flags & DXGI_ADAPTER_FLAG_SOFTWARE.0 as u32 != 0;
    let luid = format!(
        "{:08X}:{:08X}",
        desc.AdapterLuid.HighPart as u32, desc.AdapterLuid.LowPart
    );
    (
        format!(
            "{name} ({:04X}:{:04X}, luid {luid})",
            desc.VendorId, desc.DeviceId
        ),
        software,
    )
}

fn fresh_device(case: &str) -> Option<ID3D12Device> {
    let mut device = None;
    let created =
        unsafe { D3D12CreateDevice(None::<&IUnknown>, D3D_FEATURE_LEVEL_12_0, &mut device) };
    if let Err(error) = created {
        println!(
            "skip {case}: D3D12CreateDevice failed: HRESULT 0x{:08X}",
            error.code().0 as u32
        );
        return None;
    }
    let device = device.expect("successful D3D12CreateDevice returned no device");
    let (adapter, software) = adapter_info(&device);
    if software {
        println!("skip {case}: {adapter} is a software adapter");
        return None;
    }
    println!("{case}: adapter {adapter}");
    Some(device)
}

fn required_device(case: &str) -> ID3D12Device {
    fresh_device(case).unwrap_or_else(|| panic!("{case}: no D3D12 device after the probe started"))
}

fn texture_desc(format: DXGI_FORMAT, flags: D3D12_RESOURCE_FLAGS) -> D3D12_RESOURCE_DESC {
    D3D12_RESOURCE_DESC {
        Dimension: D3D12_RESOURCE_DIMENSION_TEXTURE2D,
        Alignment: 0,
        Width: WIDTH,
        Height: HEIGHT,
        DepthOrArraySize: ARRAY_SIZE,
        MipLevels: 1,
        Format: format,
        SampleDesc: DXGI_SAMPLE_DESC {
            Count: 1,
            Quality: 0,
        },
        Layout: D3D12_TEXTURE_LAYOUT_UNKNOWN,
        Flags: flags,
    }
}

fn recorded_view() -> D3D12_UNORDERED_ACCESS_VIEW_DESC {
    array_view(RECORDED_VIEW_FORMAT)
}

fn array_view(format: DXGI_FORMAT) -> D3D12_UNORDERED_ACCESS_VIEW_DESC {
    D3D12_UNORDERED_ACCESS_VIEW_DESC {
        Format: format,
        ViewDimension: RECORDED_VIEW_DIMENSION,
        Anonymous: D3D12_UNORDERED_ACCESS_VIEW_DESC_0 {
            Texture2DArray: D3D12_TEX2D_ARRAY_UAV {
                MipSlice: 0,
                FirstArraySlice: 0,
                ArraySize: ARRAY_SIZE as u32,
                PlaneSlice: 0,
            },
        },
    }
}

fn descriptor_text(desc: &D3D12_UNORDERED_ACCESS_VIEW_DESC) -> String {
    // SAFETY: every view descriptor built by this probe carries Texture2DArray.
    let array = unsafe { desc.Anonymous.Texture2DArray };
    format!(
        "format 0x{:02X}, dimension {} (TEXTURE2DARRAY), array {}",
        desc.Format.0, desc.ViewDimension.0, array.ArraySize
    )
}

fn survival_check(device: &ID3D12Device) -> WinResult<()> {
    let properties = D3D12_HEAP_PROPERTIES {
        Type: D3D12_HEAP_TYPE_UPLOAD,
        CPUPageProperty: D3D12_CPU_PAGE_PROPERTY_UNKNOWN,
        MemoryPoolPreference: D3D12_MEMORY_POOL_UNKNOWN,
        CreationNodeMask: 1,
        VisibleNodeMask: 1,
    };
    let desc = D3D12_RESOURCE_DESC {
        Dimension: D3D12_RESOURCE_DIMENSION_BUFFER,
        Alignment: 0,
        Width: 256,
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
    };
    let mut resource: Option<ID3D12Resource> = None;
    // SAFETY: the descriptions are live; the output is a new upload buffer.
    unsafe {
        device.CreateCommittedResource(
            &properties,
            D3D12_HEAP_FLAG_NONE,
            &desc,
            D3D12_RESOURCE_STATE_GENERIC_READ,
            None,
            &mut resource,
        )
    }
}

fn run_case(
    device: &ID3D12Device,
    case: &'static str,
    format: DXGI_FORMAT,
    flags: D3D12_RESOURCE_FLAGS,
    state: D3D12_RESOURCE_STATES,
    view: Option<D3D12_UNORDERED_ACCESS_VIEW_DESC>,
) -> CaseResult {
    let properties = D3D12_HEAP_PROPERTIES {
        Type: D3D12_HEAP_TYPE_DEFAULT,
        CPUPageProperty: D3D12_CPU_PAGE_PROPERTY_UNKNOWN,
        MemoryPoolPreference: D3D12_MEMORY_POOL_UNKNOWN,
        CreationNodeMask: 1,
        VisibleNodeMask: 1,
    };
    let desc = texture_desc(format, flags);
    let mut resource: Option<ID3D12Resource> = None;
    // SAFETY: the descriptions are live; the output is a new resource.
    let created = unsafe {
        device.CreateCommittedResource(
            &properties,
            D3D12_HEAP_FLAG_NONE,
            &desc,
            state,
            None,
            &mut resource,
        )
    };
    let resource_hr = hr_text(&created);
    let resource_ok = created.is_ok();
    if created.is_err() {
        return CaseResult {
            case,
            resource: resource_hr,
            resource_ok,
            view: "not attempted".to_owned(),
            view_attempted: false,
            reason: "not queried".to_owned(),
            reason_ok: false,
            survival: "not attempted".to_owned(),
            survived: false,
        };
    }
    let resource = resource.expect("successful CreateCommittedResource returned no resource");
    let view_attempted = view.is_some();

    let view_text = match &view {
        None => "none".to_owned(),
        Some(desc) => {
            let heap: ID3D12DescriptorHeap = unsafe {
                device.CreateDescriptorHeap(&D3D12_DESCRIPTOR_HEAP_DESC {
                    Type: D3D12_DESCRIPTOR_HEAP_TYPE_CBV_SRV_UAV,
                    NumDescriptors: 1,
                    Flags: D3D12_DESCRIPTOR_HEAP_FLAG_NONE,
                    NodeMask: 0,
                })
            }
            .expect("CreateDescriptorHeap");
            let handle = unsafe { heap.GetCPUDescriptorHandleForHeapStart() };
            // SAFETY: the resource and heap are live and the handle is inside
            // the one-descriptor heap. The call returns void.
            unsafe {
                device.CreateUnorderedAccessView(
                    &resource,
                    None::<&ID3D12Resource>,
                    Some(desc),
                    handle,
                );
            }
            descriptor_text(desc)
        }
    };

    // SAFETY: the device is live; this reports the removal caused by the view call.
    let reason = unsafe { device.GetDeviceRemovedReason() };
    let reason_hr = hr_text(&reason);
    let reason_ok = reason.is_ok();
    let survival = survival_check(device);
    let survival_hr = hr_text(&survival);
    let survived = reason_ok && survival.is_ok();

    CaseResult {
        case,
        resource: resource_hr,
        resource_ok,
        view: view_text,
        view_attempted,
        reason: reason_hr,
        reason_ok,
        survival: survival_hr,
        survived,
    }
}

fn print_table(rows: &[CaseResult]) {
    println!();
    println!(
        "| case | resource HRESULT | UAV view | device reason after UAV | survival HRESULT | survived |"
    );
    println!("|---|---|---|---|---|---|");
    for row in rows {
        let survived = if row.resource_ok {
            if row.survived { "yes" } else { "no" }
        } else {
            "n/a"
        };
        println!(
            "| {} | {} | {} | {} | {} | {} |",
            row.case, row.resource, row.view, row.reason, row.survival, survived
        );
    }
}

#[test]
#[ignore = "requires a real D3D12 GPU"]
fn gpu_depth_uav_probe() {
    let Some(device) = fresh_device("A colour UAV") else {
        return;
    };
    let a = run_case(
        &device,
        "A colour UAV",
        DXGI_FORMAT_R16_UNORM,
        D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS,
        D3D12_RESOURCE_STATE_UNORDERED_ACCESS,
        Some(recorded_view()),
    );
    drop(device);

    let device = required_device("B depth no view");
    let b = run_case(
        &device,
        "B depth no view",
        DXGI_FORMAT_D32_FLOAT,
        D3D12_RESOURCE_FLAG_ALLOW_DEPTH_STENCIL,
        D3D12_RESOURCE_STATE_DEPTH_WRITE,
        None,
    );
    drop(device);

    let device = required_device("C depth + recorded UAV");
    let c = run_case(
        &device,
        "C depth + recorded UAV",
        DXGI_FORMAT_D32_FLOAT,
        D3D12_RESOURCE_FLAG_ALLOW_DEPTH_STENCIL,
        D3D12_RESOURCE_STATE_DEPTH_WRITE,
        Some(recorded_view()),
    );
    drop(device);

    let mut rows = vec![a, b, c];
    assert!(
        rows[2].resource_ok,
        "case C resource creation failed; the UAV view was not attempted"
    );
    assert!(
        rows[2].view_attempted,
        "case C did not attempt the recorded UAV view"
    );
    if !rows[2].survived {
        // C rejected: separate the missing ALLOW_UNORDERED_ACCESS flag from
        // the D32_FLOAT / R16_UNORM format mismatch on fresh devices.
        let device = required_device("D depth + flag + recorded UAV");
        rows.push(run_case(
            &device,
            "D depth + flag + recorded UAV",
            DXGI_FORMAT_D32_FLOAT,
            DEPTH_UAV_FLAGS,
            D3D12_RESOURCE_STATE_DEPTH_WRITE,
            Some(recorded_view()),
        ));
        drop(device);

        let device = required_device("E depth + flag + R32_FLOAT UAV");
        rows.push(run_case(
            &device,
            "E depth + flag + R32_FLOAT UAV",
            DXGI_FORMAT_D32_FLOAT,
            DEPTH_UAV_FLAGS,
            D3D12_RESOURCE_STATE_DEPTH_WRITE,
            Some(array_view(DXGI_FORMAT_R32_FLOAT)),
        ));
        drop(device);

        // F isolates the view format on a legal colour UAV resource; G keeps
        // the recorded depth resource and changes only the view format to the
        // R32 family that contains D32_FLOAT.
        let device = required_device("F colour + R32_FLOAT UAV");
        rows.push(run_case(
            &device,
            "F colour + R32_FLOAT UAV",
            DXGI_FORMAT_R16_UNORM,
            D3D12_RESOURCE_FLAG_ALLOW_UNORDERED_ACCESS,
            D3D12_RESOURCE_STATE_UNORDERED_ACCESS,
            Some(array_view(DXGI_FORMAT_R32_FLOAT)),
        ));
        drop(device);

        let device = required_device("G depth + R32_FLOAT UAV");
        rows.push(run_case(
            &device,
            "G depth + R32_FLOAT UAV",
            DXGI_FORMAT_D32_FLOAT,
            D3D12_RESOURCE_FLAG_ALLOW_DEPTH_STENCIL,
            D3D12_RESOURCE_STATE_DEPTH_WRITE,
            Some(array_view(DXGI_FORMAT_R32_FLOAT)),
        ));
        drop(device);
    }

    print_table(&rows);

    assert!(
        rows[0].survived,
        "colour UAV control was rejected; the probe cannot attribute case C"
    );
    assert!(
        rows[1].survived,
        "the depth resource without a UAV view was rejected"
    );
    for row in &rows[2..] {
        if row.view_attempted {
            assert_eq!(
                row.survived, row.reason_ok,
                "{} device reason and survival check disagree",
                row.case
            );
        } else {
            assert_eq!(
                row.reason, "not queried",
                "{} did not attempt a view but recorded a device reason",
                row.case
            );
            assert!(
                !row.survived,
                "{} reported survival without attempting a view",
                row.case
            );
        }
    }
    if rows[2].survived {
        println!(
            "case C: accepted on this fresh device; the run-224 rejection is not reproducible in this shape"
        );
    } else {
        println!("case C: rejected; the device did not survive the recorded UAV view");
    }
}
