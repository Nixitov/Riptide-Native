//! Lower the title's streaming budgets, as LARP's pager does.
//!
//! The title sets its own pool and category budgets at graphics init
//! (`xmem_set_stream_budgets`): constants sized for a console's memory. A
//! card with less memory than that needs the title to stream less, so the
//! budgets are lowered after the pager's init and before any hand-out. The
//! title's fit then thins the lowest-priority owners itself.
//!
//! RVAs are facts about `game_scarlett_master.exe` 1.0.2.1 (PE timestamp
//! `0x6af783d4`, SizeOfImage `0xb06d000`), verified statically: the pager
//! init entry bytes match LARP's signature and the budget/category fields are
//! in `.data`. No game data is stored here.

/// `xmem_pager_init`: its first whole instructions (four pushes).
pub const PAGER_INIT_RVA: usize = 0x1E6_C110;
pub const PAGER_INIT_ENTRY: [u8; 8] = [0x41, 0x57, 0x41, 0x56, 0x41, 0x55, 0x41, 0x54];
/// `g_mem_stream_pool_budget` (u64 bytes).
pub const POOL_BUDGET_RVA: usize = 0x9C3_E060;
/// `g_mem_stream_category_budgets`: ten u64s.
pub const CATEGORY_BUDGETS_RVA: usize = 0x98D_26E0;
pub const CATEGORY_COUNT: usize = 10;
/// The title's Series X pool budget, 6236 MB.
pub const SERIES_X_BUDGET: u64 = 6_236 << 20;
/// Auto applies only below this physical size (a 12 GB card, not a 16 GB).
pub const AUTO_LIMIT: u64 = 13 << 30;

/// The bytes to answer with, and where the number came from. `None` leaves
/// the title's own budget alone.
///
/// `env_mb` is `RIPTIDE_STREAM_BUDGET_MB`; `physical` the adapter's dedicated
/// memory; `process` the DXGI video-memory budget; `own` the title's pool
/// budget; `fraction` the `RIPTIDE_STREAM_BUDGET_FRACTION` divisor (default
/// 3). Only ever lower, and never below one 64 KiB page.
pub fn target_bytes(
    env_mb: Option<u64>,
    physical: u64,
    process: u64,
    own: u64,
    fraction: u64,
) -> Option<(u64, &'static str)> {
    let (asked, source) = match env_mb {
        Some(mb) if mb > 0 => (mb << 20, "env"),
        _ if physical > 0 && physical < AUTO_LIMIT => {
            ((process.min(physical) / fraction.max(1)) & !0xFFFF, "auto")
        }
        _ => return None,
    };
    (asked != 0 && asked < own && asked >= 0x10000).then_some((asked, source))
}

/// One category budget scaled by the pool's ratio, 64 KiB-aligned.
pub fn scale_category(category: u64, asked: u64, own: u64) -> u64 {
    if own == 0 {
        return category;
    }
    ((u128::from(category) * u128::from(asked) / u128::from(own)) as u64) & !0xFFFF
}

/// The build the RVAs belong to: PE timestamp and SizeOfImage.
pub const PE_TIMESTAMP: u32 = 0x6af7_83d4;
pub const PE_IMAGE_SIZE: u32 = 0x0b06_d000;

/// The `(timestamp, SizeOfImage)` a PE image header names, or `None`.
pub fn build_identity(image: &[u8]) -> Option<(u32, u32)> {
    let at = |offset: usize| -> Option<u32> {
        let bytes = image.get(offset..offset + 4)?;
        Some(u32::from_le_bytes(bytes.try_into().ok()?))
    };
    let pe = at(0x3c)? as usize;
    if image.get(pe..pe + 4)? != b"PE\0\0" {
        return None;
    }
    Some((at(pe + 8)?, at(pe + 24 + 56)?))
}

/// The pool bytes, source and scaled categories a run should write, or `None`
/// when the title's own budget stays. Pure, so the rule is testable off-game.
pub fn plan(
    own: u64,
    categories: &[u64],
    env_mb: Option<u64>,
    physical: u64,
    process: u64,
    fraction: u64,
) -> Option<(u64, &'static str, Vec<u64>)> {
    let (asked, source) = target_bytes(env_mb, physical, process, own, fraction)?;
    let scaled = categories
        .iter()
        .map(|&category| scale_category(category, asked, own))
        .collect();
    Some((asked, source, scaled))
}

/// Lower the title's pool and category budgets in its mapped image. Called at
/// the pager init entry, after the title has set them and before any hand-out.
pub fn apply(base: usize, physical: u64, process: u64) {
    if base == 0 {
        eprintln!("STREAM-BUDGET off reason=build");
        return;
    }
    // SAFETY: `base` is the mapped title image; the header fields are read
    // with the same bounds a PE loader uses.
    let header = unsafe { std::slice::from_raw_parts(base as *const u8, 0x200) };
    if build_identity(header) != Some((PE_TIMESTAMP, PE_IMAGE_SIZE)) {
        eprintln!("STREAM-BUDGET off reason=build");
        return;
    }
    // SAFETY: the entry bytes are in the mapped image.
    let entry = unsafe { std::slice::from_raw_parts((base + PAGER_INIT_RVA) as *const u8, 8) };
    // The hook byte is still the installed `int3` when the handler runs, so
    // the rest of the entry is what the signature check can compare.
    let entry_ok =
        entry == PAGER_INIT_ENTRY || (entry[0] == 0xCC && entry[1..] == PAGER_INIT_ENTRY[1..]);
    if !entry_ok {
        eprintln!("STREAM-BUDGET off reason=entry");
        return;
    }
    // SAFETY: the pool budget is an eight-byte global in the image.
    let pool = (base + POOL_BUDGET_RVA) as *mut u64;
    let own = unsafe { pool.read_volatile() };
    let categories_ptr = (base + CATEGORY_BUDGETS_RVA) as *mut u64;
    let mut before = [0u64; CATEGORY_COUNT];
    // SAFETY: ten eight-byte globals in the image.
    unsafe {
        for (index, value) in before.iter_mut().enumerate() {
            *value = categories_ptr.add(index).read_volatile();
        }
    }
    let env = std::env::var("RIPTIDE_STREAM_BUDGET_MB")
        .ok()
        .and_then(|value| value.trim().parse::<u64>().ok());
    let fraction = std::env::var("RIPTIDE_STREAM_BUDGET_FRACTION")
        .ok()
        .and_then(|value| value.trim().parse::<u64>().ok())
        .unwrap_or(3);
    let Some((asked, source, after)) = plan(own, &before, env, physical, process, fraction) else {
        eprintln!(
            "STREAM-BUDGET title={} answered={} source=off physical={} process={} categories=-",
            own >> 20,
            own >> 20,
            physical >> 20,
            process >> 20
        );
        return;
    };
    // SAFETY: the same globals, lowered in place.
    unsafe {
        for (index, value) in after.iter().enumerate() {
            categories_ptr.add(index).write_volatile(*value);
        }
        pool.write_volatile(asked);
    }
    let mb = |values: &[u64]| {
        values
            .iter()
            .map(|value| format!("{}", value >> 20))
            .collect::<Vec<_>>()
            .join(",")
    };
    eprintln!(
        "STREAM-BUDGET title={} answered={} source={} physical={} process={} categories={}->{}",
        own >> 20,
        asked >> 20,
        source,
        physical >> 20,
        process >> 20,
        mb(&before),
        mb(&after)
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn auto_applies_only_below_thirteen_gib_and_takes_a_third() {
        let own = SERIES_X_BUDGET;
        // 12 GiB card, 8 GiB process budget: min/3, 64 KiB aligned.
        let (bytes, source) =
            target_bytes(None, 12 << 30, 8 << 30, own, 3).expect("auto on 12 GiB");
        assert_eq!(source, "auto");
        assert_eq!(bytes, ((8u64 << 30) / 3) & !0xFFFF);
        // 16 GiB card: the title's own stands.
        assert_eq!(target_bytes(None, 16 << 30, 12 << 30, own, 3), None);
        assert_eq!(target_bytes(None, 0, 12 << 30, own, 3), None);
    }

    #[test]
    fn auto_on_this_cards_twelve_gib_takes_a_tunable_share() {
        let own = SERIES_X_BUDGET;
        // This machine: 12,227 MiB dedicated, an 11 GiB local budget.
        let physical = 12_227 << 20;
        let process = 11 << 30;
        let (bytes, source) = target_bytes(None, physical, process, own, 3).expect("auto third");
        assert_eq!(source, "auto");
        assert_eq!(bytes >> 20, 3_754);
        assert_eq!(bytes & 0xFFFF, 0, "64 KiB aligned");
        // A larger divisor answers less.
        let (quarter, _) = target_bytes(None, physical, process, own, 4).expect("auto quarter");
        assert_eq!(quarter >> 20, 2_816);
        assert!(quarter < bytes);
        // A zero divisor is treated as one, not a division by zero.
        assert_eq!(
            target_bytes(None, physical, process, own, 0),
            target_bytes(None, physical, process, own, 1)
        );
    }

    #[test]
    fn the_env_budget_wins_and_only_lowers() {
        let own = SERIES_X_BUDGET;
        assert_eq!(
            target_bytes(Some(4096), 16 << 30, 12 << 30, own, 3),
            Some((4096 << 20, "env"))
        );
        // At or above the title's own is refused.
        assert_eq!(target_bytes(Some(8192), 12 << 30, 8 << 30, own, 3), None);
        assert_eq!(
            target_bytes(Some(SERIES_X_BUDGET >> 20), 12 << 30, 8 << 30, own, 3),
            None
        );
    }

    #[test]
    fn the_build_identity_is_read_from_a_pe_header() {
        let mut header = [0u8; 0x200];
        header[0x3c..0x40].copy_from_slice(&0x80u32.to_le_bytes());
        header[0x80..0x84].copy_from_slice(b"PE\0\0");
        header[0x88..0x8c].copy_from_slice(&PE_TIMESTAMP.to_le_bytes());
        header[0x80 + 24 + 56..0x80 + 24 + 60].copy_from_slice(&PE_IMAGE_SIZE.to_le_bytes());
        assert_eq!(build_identity(&header), Some((PE_TIMESTAMP, PE_IMAGE_SIZE)));
        header[0x88] ^= 1;
        assert_ne!(build_identity(&header), Some((PE_TIMESTAMP, PE_IMAGE_SIZE)));
    }

    #[test]
    fn the_plan_lowers_the_pool_and_scales_every_category() {
        let own = SERIES_X_BUDGET;
        let categories = [own, own / 2, 0, 64 << 10];
        let (asked, source, after) =
            plan(own, &categories, Some(4096), 16 << 30, 12 << 30, 3).expect("env plan");
        assert_eq!((asked, source), (4096 << 20, "env"));
        assert_eq!(after.len(), categories.len());
        assert_eq!(after[0], 4096 << 20);
        assert_eq!(after[1], (2048 << 20) & !0xFFFF);
        assert_eq!(after[2], 0);
        assert_eq!(plan(own, &categories, None, 16 << 30, 12 << 30, 3), None);
    }

    #[test]
    fn a_category_is_scaled_by_the_pools_ratio_and_aligned() {
        let own = 6_236 << 20;
        let asked = 4_096 << 20;
        let half = own / 2;
        let scaled = scale_category(half, asked, own);
        assert_eq!(scaled & 0xFFFF, 0, "64 KiB aligned");
        assert_eq!(
            scaled,
            ((u128::from(half) * u128::from(asked) / u128::from(own)) as u64) & !0xFFFF
        );
        assert_eq!(scale_category(0, asked, own), 0);
        assert_eq!(scale_category(0x1234_5678, asked, 0), 0x1234_5678);
    }
}
