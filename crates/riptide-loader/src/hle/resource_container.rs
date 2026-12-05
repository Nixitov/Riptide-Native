//! Named deviation: skip the generic hash erase on resource/copy containers.
//!
//! The title's `0x538d330` erase wrapper receives the container in `rcx` and
//! the container's erase table in `rcx+0x18`. The resource/copy containers
//! have a resource vtable (`0x66314a8`/`0x66314b0`/`0x6631250`); their table
//! fields are not hash nodes, so the generic erase at `0x538d410` computes a
//! huge node metadata and underflows. The hook checks the wrapper's container
//! vtable and returns the not-found path without touching the resource
//! container. Real hash-table erases proceed.

/// Stable identifier used in the log and in evidence.
pub const ID: &str = "resource-container-class-mismatch";
/// The erase wrapper entry that receives the container in rcx.
pub const SITE: usize = 0x538d330;
/// The wrapper prologue bytes.
pub const ORIGINAL: &[u8] = &[
    0x41, 0x57, 0x41, 0x56, 0x41, 0x54, 0x56, 0x57, 0x53, 0x48, 0x83, 0xec, 0x68,
];
/// The resource/copy class vtables.
pub const RESOURCE_VTABLES: &[usize] = &[0x66314a8, 0x66314b0, 0x6631250];
/// When the deviation can be removed.
pub const REMOVAL: &str = "when the title's erase path distinguishes container classes, or the HLE resource/command exposes the container kind";

/// Identifier for the sentinel guard at the generic erase `0x538d410`.
pub const SENTINEL_GUARD_ID: &str = "hash-sentinel-guard";
/// When the sentinel guard can be removed.
pub const SENTINEL_GUARD_REMOVAL: &str = "when the title's erase path distinguishes a hash bucket head/sentinel from a data node, or the container kind is exposed";
/// The masked end/head marker observed at the fault node.
pub const SENTINEL_MASK: u64 = 0x00ff_ffff_ffff_fff0;

/// Whether the node is outside the table's pool `[begin, end)`.
#[must_use]
pub fn is_foreign_node(node: u64, begin: u64, end: u64) -> bool {
    begin == 0 || end <= begin || node < begin || node >= end
}

/// Whether the node is a bucket head/sentinel rather than a data node.
///
/// Data nodes in one table live in one pool region; their masked link words
/// point back into that region. A sentinel/head carries the `SENTINEL_MASK`
/// (or another non-pool link such as a title-image address). A null link is
/// left to the normal path.
#[must_use]
pub fn is_sentinel_node(node: u64, node0: u64, node8: u64) -> bool {
    let region = node >> 32;
    let link0 = node0 & !0xf;
    let link8 = node8 & !0xf;
    link8 == SENTINEL_MASK
        || (link0 != 0 && (link0 >> 32) != region)
        || (link8 != 0 && (link8 >> 32) != region)
}

/// Whether `vtable` is one of the resource/copy class vtables, relative to the
/// title base.
#[must_use]
pub fn is_resource_vtable(vtable: usize, base: usize) -> bool {
    let rva = vtable.wrapping_sub(base);
    RESOURCE_VTABLES.contains(&rva)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_bucket_head_is_not_a_data_node() {
        // The fault node: title-image n0 and the mask n8.
        assert!(is_sentinel_node(
            0xdf9ff0fe0,
            0x7ffeb84e01b7,
            0x00ffffffffffffff
        ));
        // Observed type-5 data nodes: links stay in the node's pool region.
        assert!(!is_sentinel_node(0xdf947f010, 0xdf947e465, 0xdf947e464));
        // A null link is left to the normal path.
        assert!(!is_sentinel_node(0xdf947f010, 0, 0));
        // The fault node is foreign: the out struct's begin was 0.
        assert!(is_foreign_node(0xdf983cc40, 0, 0xdfa130f70));
        assert!(!is_foreign_node(0xdf983cc40, 0xdf983c000, 0xdf983d000));
    }

    #[test]
    fn only_the_resource_vtables_are_classified() {
        let base = 0x7ff8_0000_0000;
        assert!(is_resource_vtable(base + 0x66314a8, base));
        assert!(is_resource_vtable(base + 0x66314b0, base));
        assert!(is_resource_vtable(base + 0x6631250, base));
        assert!(!is_resource_vtable(base + 0x658da80, base));
        assert!(!is_resource_vtable(0xdfa138720, base));
    }
}
