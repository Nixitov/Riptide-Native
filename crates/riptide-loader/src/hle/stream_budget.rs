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
/// budget. Only ever lower, and never below one 64 KiB page.
pub fn target_bytes(
    env_mb: Option<u64>,
    physical: u64,
    process: u64,
    own: u64,
) -> Option<(u64, &'static str)> {
    let asked = match env_mb {
        Some(mb) if mb > 0 => mb << 20,
        _ if physical > 0 && physical < AUTO_LIMIT => (process.min(physical) / 3) & !0xFFFF,
        _ => return None,
    };
    (asked != 0 && asked < own && asked >= 0x10000)
        .then_some((asked, if env_mb.is_some() { "env" } else { "auto" }))
}

/// One category budget scaled by the pool's ratio, 64 KiB-aligned.
pub fn scale_category(category: u64, asked: u64, own: u64) -> u64 {
    if own == 0 {
        return category;
    }
    ((u128::from(category) * u128::from(asked) / u128::from(own)) as u64) & !0xFFFF
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn auto_applies_only_below_thirteen_gib_and_takes_a_third() {
        let own = SERIES_X_BUDGET;
        // 12 GiB card, 8 GiB process budget: min/3, 64 KiB aligned.
        let (bytes, source) = target_bytes(None, 12 << 30, 8 << 30, own).expect("auto on 12 GiB");
        assert_eq!(source, "auto");
        assert_eq!(bytes, ((8u64 << 30) / 3) & !0xFFFF);
        // 16 GiB card: the title's own stands.
        assert_eq!(target_bytes(None, 16 << 30, 12 << 30, own), None);
        assert_eq!(target_bytes(None, 0, 12 << 30, own), None);
    }

    #[test]
    fn the_env_budget_wins_and_only_lowers() {
        let own = SERIES_X_BUDGET;
        assert_eq!(
            target_bytes(Some(4096), 16 << 30, 12 << 30, own),
            Some((4096 << 20, "env"))
        );
        // At or above the title's own is refused.
        assert_eq!(target_bytes(Some(8192), 12 << 30, 8 << 30, own), None);
        assert_eq!(
            target_bytes(Some((SERIES_X_BUDGET >> 20) as u64), 12 << 30, 8 << 30, own),
            None
        );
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
