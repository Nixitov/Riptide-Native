use std::collections::BTreeSet;

use riptide_mem::{
    AddressSpace, BudgetResource, MemError, MemoryBudget, PAGE_SIZE, PageNumber, PageState, Profile,
};

#[test]
fn a_physical_request_crossing_the_cap_changes_nothing() {
    let mut budget = MemoryBudget::low_memory();
    budget.physical_pages = 3;
    let mut space = AddressSpace::with_budget(budget);
    let pages = space.allocate_physical(2).unwrap();
    let before = space.usage();

    assert_eq!(
        space.allocate_physical(2),
        Err(MemError::BudgetExceeded {
            resource: BudgetResource::PhysicalPages,
            requested: 2,
            in_use: 2,
            cap: 3,
        })
    );
    assert_eq!(space.usage(), before);
    let last = space.allocate_physical(1).unwrap();
    assert_eq!(last[0].index(), pages[1].index() + 1);
    assert_eq!(space.usage().physical_pages.in_use, 3);

    space.free_physical(&pages[..1]).unwrap();
    assert_eq!(space.allocate_physical(1).unwrap(), pages[..1]);
    assert_eq!(space.usage().physical_pages.in_use, 3);
}

#[test]
fn aliases_charge_duplicate_mappings_and_failed_replacements_are_atomic() {
    let mut budget = MemoryBudget::low_memory();
    budget.alias_pages = 2;
    let mut space = AddressSpace::with_budget(budget);
    let at = |page| PAGE_SIZE * page;
    space.reserve(at(0)..at(5)).unwrap();
    let pages = space.allocate_physical(3).unwrap();
    let (p, q, r) = (pages[0], pages[1], pages[2]);
    space.map(at(0), &pages[..2]).unwrap();
    assert_eq!(space.usage().alias_pages.in_use, 0);
    space.map(at(2), &[p, r]).unwrap();
    assert_eq!(space.usage().alias_pages.in_use, 1);

    let before = space.usage();
    assert_eq!(
        space.alias(at(3), at(0), 2 * PAGE_SIZE),
        Err(MemError::BudgetExceeded {
            resource: BudgetResource::AliasPages,
            requested: 2,
            in_use: 1,
            cap: 2,
        })
    );
    assert_eq!(space.usage(), before);
    assert_eq!(space.query(at(3)), PageState::Mapped { physical: r });
    assert_eq!(space.query(at(4)), PageState::Reserved);
    assert_eq!(space.physical_refcount(p), Some(2));
    assert_eq!(space.physical_refcount(q), Some(1));
    assert_eq!(space.physical_refcount(r), Some(1));

    space.alias(at(3), at(0), PAGE_SIZE).unwrap();
    assert_eq!(space.usage().alias_pages.in_use, 2);
    space.map(at(3), &[q]).unwrap();
    assert_eq!(space.usage().alias_pages.in_use, 2);
    assert_eq!(
        space.map(at(4), &[q]),
        Err(MemError::BudgetExceeded {
            resource: BudgetResource::AliasPages,
            requested: 1,
            in_use: 2,
            cap: 2,
        })
    );

    // Removing the original mapping also frees one alias slot.
    space.unmap(at(1), 1).unwrap();
    assert_eq!(space.usage().alias_pages.in_use, 1);
    assert_eq!(space.physical_refcount(q), Some(1));
    space.map(at(4), &[q]).unwrap();
    assert_eq!(space.usage().alias_pages.in_use, 2);
    assert_eq!(space.physical_refcount(q), Some(2));
    space.free_physical(&[r]).unwrap();
}

#[test]
fn both_profiles_run_the_same_sequence_until_a_cap_is_hit() {
    let default = MemoryBudget::default_profile();
    let low = MemoryBudget::low_memory();
    assert_eq!(
        AddressSpace::new().usage(),
        AddressSpace::with_budget(default).usage()
    );
    assert_eq!(low.physical_pages, 114_688);
    assert_eq!(low.alias_pages, 262_144);
    assert_eq!(low.staging_bytes, 268_435_456);
    assert_eq!(low.shader_directory_entries, 2_097_152);

    for (budget, profile, name) in [
        (default, Profile::Default, "Default"),
        (low, Profile::LowMemory, "LowMemory"),
    ] {
        let mut space = AddressSpace::with_budget(budget);
        let empty = space.usage();
        assert_eq!(empty.profile, profile);
        assert_eq!(empty.profile.name(), name);
        assert_eq!(empty.physical_pages.cap, budget.physical_pages);
        assert_eq!(empty.alias_pages.cap, budget.alias_pages);
        assert_eq!(empty.staging_bytes.cap, budget.staging_bytes);
        assert_eq!(
            empty.shader_directory_entries.cap,
            budget.shader_directory_entries
        );

        space.reserve(0..2 * PAGE_SIZE).unwrap();
        let pages = space.allocate_physical(1).unwrap();
        space.map(0, &pages).unwrap();
        space.alias(PAGE_SIZE, 0, PAGE_SIZE).unwrap();
        space.write(0, &[42]).unwrap();
        let mut aliased = [0];
        space.read(PAGE_SIZE, &mut aliased).unwrap();
        assert_eq!(aliased, [42]);
        assert_eq!(space.usage().physical_pages.in_use, 1);
        assert_eq!(space.usage().alias_pages.in_use, 1);

        space.reserve_staging(low.staging_bytes).unwrap();
        space
            .reserve_directory_entries(low.shader_directory_entries)
            .unwrap();
        let full = space.usage();
        assert_eq!(full.staging_bytes.in_use, low.staging_bytes);
        assert_eq!(
            full.shader_directory_entries.in_use,
            low.shader_directory_entries
        );
        let staging = space.reserve_staging(1);
        let directory = space.reserve_directory_entries(1);
        let extra = u64::from(profile == Profile::Default);
        if extra == 0 {
            assert_eq!(
                staging,
                Err(MemError::BudgetExceeded {
                    resource: BudgetResource::StagingBytes,
                    requested: 1,
                    in_use: low.staging_bytes,
                    cap: low.staging_bytes,
                })
            );
            assert_eq!(
                directory,
                Err(MemError::BudgetExceeded {
                    resource: BudgetResource::ShaderDirectoryEntries,
                    requested: 1,
                    in_use: low.shader_directory_entries,
                    cap: low.shader_directory_entries,
                })
            );
            assert_eq!(space.usage(), full);
        } else {
            staging.unwrap();
            directory.unwrap();
        }
        space.release_staging(1 + extra).unwrap();
        space.release_directory_entries(1 + extra).unwrap();
        space.reserve_staging(1).unwrap();
        space.reserve_directory_entries(1).unwrap();
        assert_eq!(space.usage(), full);
        space.release_staging(low.staging_bytes).unwrap();
        space
            .release_directory_entries(low.shader_directory_entries)
            .unwrap();
        space.unmap(0, 2).unwrap();
        space.free_physical(&pages).unwrap();
        assert_eq!(space.usage(), empty);
    }
}

#[test]
fn accounting_rejects_overflow_and_over_release() {
    let mut space = AddressSpace::new();
    space.reserve_staging(u64::MAX).unwrap();
    assert_eq!(
        space.reserve_staging(1),
        Err(MemError::BudgetExceeded {
            resource: BudgetResource::StagingBytes,
            requested: 1,
            in_use: u64::MAX,
            cap: u64::MAX,
        })
    );
    let before = space.usage();
    assert_eq!(
        space.release_directory_entries(1),
        Err(MemError::BudgetUnderflow {
            resource: BudgetResource::ShaderDirectoryEntries,
            released: 1,
            in_use: 0,
        })
    );
    assert_eq!(space.usage(), before);
    space.release_staging(u64::MAX).unwrap();
    assert!(space.release_staging(1).is_err());
    assert_eq!(space.usage().staging_bytes.in_use, 0);
}

fn alias_count(mapping: &[Option<PageNumber>]) -> u64 {
    let mapped: Vec<_> = mapping.iter().flatten().collect();
    let distinct: BTreeSet<_> = mapped.iter().copied().collect();
    (mapped.len() - distinct.len()) as u64
}

#[test]
fn randomized_budget_usage_matches_model() {
    const SLOTS: usize = 6;
    let mut small = MemoryBudget::low_memory();
    small.physical_pages = 3;
    small.alias_pages = 2;
    small.staging_bytes = 7;
    small.shader_directory_entries = 5;

    for budget in [
        MemoryBudget::default_profile(),
        MemoryBudget::low_memory(),
        small,
    ] {
        for seed in 0_u64..64 {
            let mut state = seed;
            let mut next = |limit: usize| {
                state = state
                    .wrapping_mul(6_364_136_223_846_793_005)
                    .wrapping_add(1);
                (state >> 32) as usize % limit
            };
            let mut space = AddressSpace::with_budget(budget);
            space.reserve(0..SLOTS as u64 * PAGE_SIZE).unwrap();
            let mut live = Vec::new();
            let mut mapping = [None; SLOTS];
            let mut staging = 0;
            let mut directory = 0;

            for step in 0..200 {
                let at = next(SLOTS);
                let count = 1 + next((SLOTS - at).min(3));
                let slots = at..at + count;
                let address = at as u64 * PAGE_SIZE;
                let before = space.usage();
                let context = format!("budget {budget:?}, seed {seed}, step {step}");
                match next(6) {
                    0 => {
                        let result = space.allocate_physical(count);
                        if (live.len() + count) as u64 <= budget.physical_pages {
                            live.extend(result.expect(&context));
                        } else {
                            assert!(
                                matches!(result, Err(MemError::BudgetExceeded { .. })),
                                "{context}"
                            );
                            assert_eq!(space.usage(), before, "{context}");
                        }
                    }
                    1 if !live.is_empty() => {
                        let index = next(live.len());
                        let page = live[index];
                        let refs =
                            mapping.iter().filter(|&&entry| entry == Some(page)).count() as u32;
                        let result = space.free_physical(&[page]);
                        if refs == 0 {
                            result.expect(&context);
                            live.swap_remove(index);
                        } else {
                            assert_eq!(
                                result,
                                Err(MemError::PhysicalPageBusy { page, refs }),
                                "{context}"
                            );
                        }
                    }
                    2 if !live.is_empty() => {
                        let pages: Vec<_> = (0..count).map(|_| live[next(live.len())]).collect();
                        let mut candidate = mapping;
                        for (slot, page) in candidate[slots].iter_mut().zip(&pages) {
                            *slot = Some(*page);
                        }
                        let result = space.map(address, &pages);
                        if alias_count(&candidate) <= budget.alias_pages {
                            result.expect(&context);
                            mapping = candidate;
                        } else {
                            assert!(
                                matches!(result, Err(MemError::BudgetExceeded { .. })),
                                "{context}"
                            );
                            assert_eq!(space.usage(), before, "{context}");
                        }
                    }
                    3 => {
                        space.unmap(address, count).expect(&context);
                        mapping[slots].fill(None);
                    }
                    action @ (4 | 5) => {
                        let amount = count as u64;
                        let is_staging = action == 4;
                        let (used, cap) = if is_staging {
                            (&mut staging, budget.staging_bytes)
                        } else {
                            (&mut directory, budget.shader_directory_entries)
                        };
                        if next(2) == 0 {
                            let result = if is_staging {
                                space.reserve_staging(amount)
                            } else {
                                space.reserve_directory_entries(amount)
                            };
                            if *used + amount <= cap {
                                result.expect(&context);
                                *used += amount;
                            } else {
                                assert!(
                                    matches!(result, Err(MemError::BudgetExceeded { .. })),
                                    "{context}"
                                );
                                assert_eq!(space.usage(), before, "{context}");
                            }
                        } else {
                            let amount = amount.min(*used);
                            if is_staging {
                                space.release_staging(amount).expect(&context);
                            } else {
                                space.release_directory_entries(amount).expect(&context);
                            }
                            *used -= amount;
                        }
                    }
                    _ => {}
                }
                let usage = space.usage();
                for (reported, modeled) in [
                    (usage.physical_pages, live.len() as u64),
                    (usage.alias_pages, alias_count(&mapping)),
                    (usage.staging_bytes, staging),
                    (usage.shader_directory_entries, directory),
                ] {
                    assert_eq!(reported.in_use, modeled, "{context}");
                    assert!(reported.in_use <= reported.cap, "{context}");
                }
                for (i, entry) in mapping.iter().enumerate() {
                    let expected = entry.map_or(PageState::Reserved, |physical| {
                        PageState::Mapped { physical }
                    });
                    assert_eq!(space.query(i as u64 * PAGE_SIZE), expected, "{context}");
                }
            }
        }
    }
}
