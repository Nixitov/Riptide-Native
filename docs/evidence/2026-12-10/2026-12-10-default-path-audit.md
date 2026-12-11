# Default-path audit since the last good real-GPU run (`c096ff08` / screen-long-f)

Date: 2026-12-10. No game run. Fix commit `af6b2cc2`. Two bugs found and fixed;
the rest are checks for the real-GPU plan (`docs/design/descriptor-records.md`
§10.4).

## Per commit (default path only; record/record-window switches are off)

| commit | on NVIDIA | risk | per-frame cost |
|---|---|---|---|
| e5e0a733, 3caf78b6 | title API reports 32/16/128/128 | any path mixing title and host strides: audited; `host_offset`/`host_stride` per kind | none |
| 8a955074 | heap placement sized by console stride | title-facing only | none |
| e903aa53 | title shadow is console-stride, host heap count x H | **shadow copy over-read (fixed)** | none |
| f7c86c68, 92f667b4 | host addresses scaled by H from the heap's device | **increment cache poisoning (fixed)** | one div + one atomic per host cell |
| 68446522, 0fdbb114 | CopyDescriptors steps/copies host cells by H | same-kind src/dst, so contiguous CPU fallback is correct | per copy |
| 857b1706 | title cell writes bounded by console stride | none | none |
| f395de71, 2eacfe9f, bf830345 | tail kind from the pack; CBV over loader uploads; null VA-0 | creates no new allocation beyond the existing upload; all 256-aligned | per tail cell |
| 62035514 | releases deferred to the scheduler | an open list that never submits keeps hosts live (fail closed) -> VRAM watch | per release |
| a18428f5 | cap 1,000,000 (NVIDIA already refused more) | one fewer failed create at boot | once |

## Bugs fixed

1. `copy_view_to_shadow` copied `console_stride` bytes (RTV/DSV 128) out of a
   host cell that is `host_increment` wide (WARP DSV 8, NVIDIA 32): a 96-120
   byte over-read, past the heap end at the last cells. Now
   `shadow_copy_bytes = min(H, C)`.
2. `host_increment` cached the 32 fallback when no device existed; on a kind
   whose real increment differs (DSV) every later host offset would be wrong.
   Production now returns 32 without caching; tests seed it under `cfg(test)`.

Tests: `the_title_shadow_copies_only_the_host_descriptor_bytes`,
`a_missing_device_does_not_pin_the_host_increment`,
`a_missing_device_does_not_pin_the_host_offset`; 930 tests debug + release;
`cargo fmt -p riptide-loader --check` and
`cargo clippy -p riptide-loader --lib --release --no-deps -D warnings` clean
(the workspace-wide fmt/clippy currently trip on another helper's uncommitted
`riptide-shader` edits, left untouched).

## Hot path

The only default-path per-cell addition is `host_offset` (integer division by a
power-of-two console stride, times H) plus an atomic increment load, on mirror,
tail and copy paths. §10.4 says to compare the `CPU-PROFILE` frame delta with
`screen-long-f` and switch to a shift table if it shows.
