//! The console HLE modules this loader implements itself.
//!
//! A module lists the DLL names it serves and the exports it provides. The
//! loader checks these before host/title exports; an HLE export without a
//! `SignatureClaim` in `bind.rs` is a build-time test failure, not a silent
//! name match.

pub mod acphal;
pub(crate) mod bind_cache;
pub(crate) mod census;
pub mod copy_size;
pub(crate) mod cpu_profile;
pub mod d3d12_xs;
// Slice 1 of docs/design/descriptor-records.md: records in descriptor cells.
// Unused until slice 2 writes them; the module allows its own dead code.
pub(crate) mod descriptor_record;
pub mod dsp;
pub mod dstorage;
pub(crate) mod failure;
pub mod files;
pub(crate) mod fps;
pub mod gameinput;
pub(crate) mod gameinput_live;
pub mod gpu_only;
/// The one gate every write into a shader-visible host descriptor cell passes
/// through (`docs/evidence/2026-12-13/records-slice4-review.md` F1).
pub(crate) mod host_cells;
pub mod image_patch;
pub mod kernel;
pub(crate) mod lock_order;
// Slice 2 of docs/design/title-buffers-l0.md: mapped write-back L0 buffers.
pub(crate) mod l0_buffer;
pub mod memory;
pub(crate) mod native_bind;
pub(crate) mod native_pack;
pub mod page_pool;
pub(crate) mod rdna_desc;
pub(crate) mod region_cache;
pub mod registry;
pub mod release_scheduler;
pub mod resource_container;
pub mod resource_watch;
pub mod shader;
pub mod speech;
pub mod storage;
pub mod stream_budget;
mod text;
pub mod thread_watch;
pub(crate) mod title_map;
pub(crate) mod view_fits;
pub mod winhttp;
pub mod xapu;
pub mod xasync;
pub mod xfeatures;
pub mod xg;
pub mod xgameruntime;
pub mod xgamesave;
pub mod xgameui;
pub mod xmem;
pub mod xnetwork;
pub mod xpackage;
pub mod xuser;

pub use xmem::set_main_base;

use std::sync::OnceLock;

use riptide_pe::ImportSymbol;

pub struct HleExport {
    pub name: &'static str,
    pub address: usize,
}

pub struct HleModule {
    pub dlls: &'static [&'static str],
    pub exports: Vec<HleExport>,
}

static MODULES: OnceLock<Vec<HleModule>> = OnceLock::new();

fn modules() -> &'static [HleModule] {
    MODULES.get_or_init(|| {
        vec![
            xmem::module(),
            acphal::module(),
            xapu::module(),
            dsp::module(),
            d3d12_xs::module(),
            kernel::module(),
            xg::module(),
            xgameruntime::module(),
            gameinput::module(),
            dstorage::module(),
            files::module(),
        ]
    })
}

/// Whether `dll` is one of the console modules this layer serves. A load of
/// such a name gets a pseudo handle instead of going to the host loader.
pub fn serves(dll: &str) -> bool {
    modules().iter().any(|module| {
        module
            .dlls
            .iter()
            .any(|name| name.eq_ignore_ascii_case(dll))
    })
}

/// The address of an HLE export by name, for `GetProcAddress`.
pub fn resolve_name(dll: &str, name: &str) -> Option<usize> {
    resolve(
        dll,
        &ImportSymbol::Name {
            hint: 0,
            name: name.to_owned(),
        },
    )
}

/// Whether `address` belongs to one of our objects, tables or pseudo handles.
///
/// This is a diagnostic answer for the breakpoint logger: it decides whether a
/// title register points at something we returned or at title memory.
pub fn owner(address: usize) -> Option<&'static str> {
    if let Some(object) = gameinput::object_address() {
        let size = std::mem::size_of::<gameinput::Object>();
        if address >= object && address < object + size {
            return Some("GameInput object");
        }
    }
    let input_table = gameinput::vtable_address();
    if address >= input_table && address < input_table + 22 * 8 {
        return Some("GameInput vtable");
    }
    if let Some(object) = dstorage::object_address() {
        let size = std::mem::size_of::<dstorage::Object>();
        if address >= object && address < object + size {
            return Some("DStorage factory object");
        }
    }
    let storage_table = dstorage::vtable_address();
    if address >= storage_table && address < storage_table + 16 * 8 {
        return Some("DStorage factory vtable");
    }
    if kernel::is_pseudo_handle(address) {
        return Some("HLE pseudo handle");
    }
    None
}

/// The HLE object whose table is `vtable`, if it is one of ours.
pub fn vtable_owner(vtable: usize) -> Option<&'static str> {
    if vtable == gameinput::vtable_address() {
        Some("GameInput object")
    } else if vtable == dstorage::vtable_address() {
        Some("DStorage factory object")
    } else {
        None
    }
}

/// The address of an HLE export for `dll!symbol`, if this module set serves it.
pub fn resolve(dll: &str, symbol: &ImportSymbol) -> Option<usize> {
    for module in modules() {
        if !module
            .dlls
            .iter()
            .any(|name| name.eq_ignore_ascii_case(dll))
        {
            continue;
        }
        let wanted = match symbol {
            ImportSymbol::Name { name, .. } => name.as_str(),
            ImportSymbol::Ordinal(ordinal) => {
                // The console modules export by name, not ordinal; skip.
                let _ = ordinal;
                continue;
            }
        };
        if let Some(export) = module
            .exports
            .iter()
            .find(|export| export.name.eq_ignore_ascii_case(wanted))
        {
            return Some(export.address);
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_hle_export_has_a_signature_claim() {
        for module in modules() {
            for export in &module.exports {
                assert!(
                    crate::bind::claim(export.name).is_some(),
                    "{} has no SignatureClaim",
                    export.name
                );
            }
        }
    }

    #[test]
    fn xmem_resolves_by_name_case_insensitively() {
        let symbol = ImportSymbol::Name {
            hint: 0,
            name: "xmEMAlloc".into(),
        };
        assert!(resolve("XMEM.DLL", &symbol).is_some());
    }
}
