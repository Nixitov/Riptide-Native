title: Fake-host call-order baseline for the d3d12_xs split (Slice 0, #453, claim #713)
date: 2026-12-04
command: cargo test --color never -p riptide-loader --lib hle::d3d12_xs -- --test-threads=1 --nocapture
result: PASS: 29 fake-host callbacks are instrumented test-only; the baseline trace has 83 FAKECALL lines, 91 test ok lines, 0 failures and SHA-256 e0dae1e0eeba041ec9829ccb91ee6750cbfc5955ec5145ffbd0c3b0e985532b9; the full loader suite is 235 lib + 3 integration + 1 example = 239, all pass
host: Windows 11 Pro 10.0.26200; Rust 1.98.1 x86_64-pc-windows-msvc; no GPU; no title

# Fake-host call-order baseline for the d3d12_xs split (Slice 0, #453, claim #713)

## Scope

This is Slice 0 of the split plan in
`docs/plans/d3d12-xs-split.md` on `origin/plan/453-d3d12-xs-split`
(commit `859b41566e0d129e4cf4cf17f089b0d65c7e9abd`). The slice adds a
test-only fake-host call-order trace and captures the baseline that every later
slice must reproduce. It does not move production code.

- Slice base: `upstream/master` at
  `4a5296e82a1fd080b48a7ad5fe42b103cc49c8fd`, the head when the slice branch
  was created.
- Rebase: after the plan PR #715 merged, the branch was rebased onto
  `upstream/master` at `a763415`. That rebase brought only README, evidence,
  plan and `riptide-render` changes. At the rebase base, before this slice,
  `crates/riptide-loader/src/hle/d3d12_xs.rs` is byte-identical to `4a5296e`
  (same blob `50aae3c6367c09f80a368ca1cb5af44dbfc962de`); this slice then
  produces the after file below (blob
  `bfde029639cd427428b4b776eb4718124e1fd09f`).
- Base `crates/riptide-loader/src/hle/d3d12_xs.rs`: 581,825 bytes, 15,880
  lines, git blob `50aae3c6367c09f80a368ca1cb5af44dbfc962de`, SHA-256
  `35468a390513fb97a21378949fdfc27e20a508b93e28319e659319ed9aeea42e`.
- After this slice: 583,645 bytes, 15,912 lines, git blob
  `bfde029639cd427428b4b776eb4718124e1fd09f`, SHA-256
  `b003b671b868cf0fbace7247ccc1b8b7959d82b42b5603dc5ef9b8c768c9cf2d`.
- The 32 added lines are the `#[cfg(test)] mod test_support;` declaration and
  one trace call in each of the 29 fake-host callbacks. No other line in the
  file changed.

## Change

`crates/riptide-loader/src/hle/d3d12_xs/test_support.rs` is a new
`#[cfg(test)]`-only module. Its `fake_call(label: &'static str)` prints
`FAKECALL <label>` only when `RIPTIDE_FAKE_CALL_TRACE` is set.

```rust
pub(super) fn fake_call(label: &'static str) {
    if std::env::var_os("RIPTIDE_FAKE_CALL_TRACE").is_some() {
        eprintln!("FAKECALL {label}");
    }
}
```

The trace writes to stderr. The test runner writes the `test ... ` prefix to
stdout without a newline, so a stdout trace would merge into that prefix and
the plan's filter would lose the affected `test ... ok` lines. With stderr,
the prefix stays intact when the two streams are merged, and the filter sees
all 91 `test ... ok` lines.

Each of the 29 callbacks listed in Appendix B gets one call as its first
statement:

```rust
super::test_support::fake_call("<label>");
```

The call is fully qualified because that keeps the `d3d12_xs.rs` diff to the
declared module declaration and the 29 call lines; no import line was added to
either test module. `call_queue_slot` is a naked trampoline, not a host
callback, and is excluded.

The shim count is 29, checked with the plan's section 4.1 command. `12623` is
the post-slice line of `mod tests {`; the plan's `12619` is the base
coordinate, before the three-line module declaration.

```powershell
$testStart = 12623
$testLines = Get-Content crates/riptide-loader/src/hle/d3d12_xs.rs |
  Select-Object -Skip ($testStart - 1)
$externs = ($testLines | Select-String 'extern "system" fn ').Count
$trampolines = ($testLines | Select-String 'fn call_queue_slot').Count
$shims = $externs - $trampolines
if ($shims -ne 29) {
  throw "fake-host shim count changed: $shims (externs=$externs trampolines=$trampolines)"
}
Write-Output "externs=$externs trampolines=$trampolines shims=$shims"
```

Output: `externs=30 trampolines=1 shims=29`.

The source-level trace count is also 29, so a missing call cannot hide behind
the extern count:

```powershell
(Select-String -Path crates/riptide-loader/src/hle/d3d12_xs.rs `
  -Pattern 'super::test_support::fake_call\(' -AllMatches).Count
```

Output: `29`.

## RED: no trace before instrumentation

Before the helper and the 29 calls were added, the trace command printed no
`FAKECALL` line:

```text
exit=0
trace_lines=91
fakecall_lines=0
test_ok_lines=91
failed_lines=0
trace_sha256=69086a3950d1e5fc80c41431b39779c08adcc7c842d56ae9303bf3dcaa54b584
```

## GREEN: baseline capture

The capture follows section 4.2 exactly. PowerShell 7 is
`C:\vcpkg\downloads\tools\powershell-core-7.6.2-windows\pwsh.exe`.

```powershell
$dir = 'target/d3d12-xs-call-order'
New-Item -ItemType Directory -Force $dir | Out-Null

$env:RIPTIDE_FAKE_CALL_TRACE = '1'
cargo test --color never -p riptide-loader --lib hle::d3d12_xs `
  -- --test-threads=1 --nocapture 2>&1 |
  Tee-Object -FilePath "$dir/before.raw.log"
Remove-Item Env:RIPTIDE_FAKE_CALL_TRACE

Get-Content "$dir/before.raw.log" |
  ForEach-Object { $_ -replace "`e\[[0-9;]*m", '' } |
  Where-Object { $_ -match '^(FAKECALL |test .* \.\.\. (ok|FAILED))' } |
  Set-Content -Encoding utf8 "$dir/before.trace"
```

Output:

```text
exit=0
trace=target/d3d12-xs-call-order/before.trace
trace_lines=174
fakecall_lines=83
test_ok_lines=91
failed_lines=0
trace_sha256=e0dae1e0eeba041ec9829ccb91ee6750cbfc5955ec5145ffbd0c3b0e985532b9
```

The trace file is 10,244 bytes. It contains 83 `FAKECALL` lines and 91
`test ... ok` lines, and no `FAILED`.

## Reproducibility

A second run of the same command into `after.trace` produced the same hash,
and the plan's comparison is empty:

```text
before.trace SHA-256 e0dae1e0eeba041ec9829ccb91ee6750cbfc5955ec5145ffbd0c3b0e985532b9
after.trace  SHA-256 e0dae1e0eeba041ec9829ccb91ee6750cbfc5955ec5145ffbd0c3b0e985532b9
git diff --no-index --unified=0 before.trace after.trace
diff_exit=0
```

## Instrumented callbacks

Appendix B has 29 callbacks. The table records the base line, the label and
the number of `FAKECALL` hits in the parent-process baseline trace. The three
`hostile_*` helpers run inside the child process that the direct hostile tests
spawn to capture stderr, so their labels do not appear in the parent trace;
their call sites are still instrumented and the shim count proves all 29
exist.

| Base line | Callback | Trace label | Hits |
| --- | --- | --- | --- |
| 12767 | `signature_test_host_create` | `signature.host_create` | 5 |
| 13084 | `fake_queue_frequency` | `queue_desc.frequency` | 1 |
| 13091 | `fake_queue_signal` | `queue_desc.signal` | 1 |
| 13201 | `fake_queue_execute` | `slot18.execute` | 1 |
| 13270 | `fake_topology` | `submit.topology` | 1 |
| 13275 | `fake_stencil` | `submit.stencil` | 1 |
| 13280 | `fake_barrier` | `submit.barrier` | 2 |
| 13357 | `fake_clear` | `wait.clear` | 2 |
| 13370 | `fake_transition` | `wait.transition` | 1 |
| 13652 | `fake_allocation` | `placed_view.allocation` | 2 |
| 13670 | `fake_cbv` | `placed_view.cbv` | 1 |
| 13684 | `fake_uav` | `placed_view.uav` | 1 |
| 14191 | `fake_release` | `create3.release` | 1 |
| 14194 | `fake_gpu_address` | `create3.gpu_address` | 1 |
| 14197 | `fake_qi` | `create3.qi` | 1 |
| 14215 | `fake_create3` | `create3.create` | 1 |
| 14362 | `fake_gpu_address` | `fallback.gpu_address` | 1 |
| 14365 | `fake_absent` | `fallback.absent` | 1 |
| 14374 | `fake_create` | `fallback.create` | 1 |
| 14496 | `fake_gpu_address` | `commit.gpu_address` | 1 |
| 14499 | `fake_create` | `commit.create` | 1 |
| 14607 | `fake_create` | `query_heap.create` | 1 |
| 14774 | `fake_allocation` | `format86.allocation` | 1 |
| 14837 | `fake_rtv` | `format86.rtv` | 1 |
| 14963 | `host_get` | `dxgi_output.host_get` | 2 |
| 15079 | `hostile_heaps_host` | `hostile.heaps` | 0 (child process) |
| 15087 | `hostile_pipeline_host` | `hostile.pipeline` | 0 (child process) |
| 15092 | `hostile_probe_host` | `hostile.probe` | 0 (child process) |
| 15319 | `fake_removed` | `bracket.removed` | 50 |

## Test counts

The full suite and both list hashes are unchanged from the base.

```powershell
cargo test --color never -p riptide-loader
cargo test --color never -p riptide-loader --lib -- --list
cargo test --color never -p riptide-loader --lib hle::d3d12_xs -- --list
```

Output:

```text
running 235 tests
test result: ok. 235 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out
running 3 tests
test result: ok. 3 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out
running 1 test
test result: ok. 1 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out
running 0 tests
test result: ok. 0 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out
lib_list_count=235
lib_list_sha256=8590beea4c00049642f26783b24a738bc9da39730c3afb63115a48bb92e30b06
d3d12_xs_list_count=91
d3d12_xs_list_sha256=d6b9c742dc9ae17494852ba9ff893a9dddaabeeb9c947f339e5a307ec8ed3b4b
```

The `d3d12_xs` count and hash were measured before and after the slice and are
identical, so the 91 test names and their order did not change.

## The 91 `test ... ok` lines

```text
test hle::d3d12_xs::allocator_callback_tests::a_console_buffer_resource_and_its_srv_keep_buffer_types ... ok
test hle::d3d12_xs::allocator_callback_tests::a_console_buffer_srv_maps_its_fields_by_name ... ok
test hle::d3d12_xs::allocator_callback_tests::a_hostile_title_pointer_is_refused_without_a_dereference ... ok
test hle::d3d12_xs::allocator_callback_tests::a_minimal_host_buffer_srv_with_named_fields_is_accepted ... ok
test hle::d3d12_xs::allocator_callback_tests::a_minimal_host_buffer_uav_with_named_fields_is_accepted ... ok
test hle::d3d12_xs::allocator_callback_tests::a_six_word_texture2d_srv_gets_the_seventh_host_word ... ok
test hle::d3d12_xs::allocator_callback_tests::a_view_handle_is_valid_at_the_last_heap_slot_and_not_one_past ... ok
test hle::d3d12_xs::allocator_callback_tests::every_view_dimension_matches_the_documented_width ... ok
test hle::d3d12_xs::allocator_callback_tests::readable_wrappers_are_still_recognized ... ok
test hle::d3d12_xs::allocator_callback_tests::the_allocator_callback_records_callback_and_context ... ok
test hle::d3d12_xs::allocator_callback_tests::the_bracket_names_the_call_that_flips_the_reason ... ok
test hle::d3d12_xs::allocator_callback_tests::the_depth_stand_in_uav_is_skipped ... ok
test hle::d3d12_xs::allocator_callback_tests::the_loader_buffer_srv_words_match_the_host_struct_offsets ... ok
test hle::d3d12_xs::allocator_callback_tests::the_loader_buffer_uav_words_match_the_host_struct_offsets ... ok
test hle::d3d12_xs::allocator_callback_tests::title_pointer_refusals_are_named ... ok
test hle::d3d12_xs::tests::a_bottom_of_pipe_write_is_applied_at_submit ... ok
test hle::d3d12_xs::tests::a_cbv_call_passes_desc_then_handle_and_writes_the_shadow ... ok
test hle::d3d12_xs::tests::a_clear_maps_the_rtv_and_transitions_once ... ok
test hle::d3d12_xs::tests::a_clear_of_a_foreign_handle_is_named ... ok
test hle::d3d12_xs::tests::a_clear_with_an_overflowing_rect_count_is_refused ... ok
test hle::d3d12_xs::tests::a_committed_resource_is_not_found_by_a_zero_title_address ... ok
test hle::d3d12_xs::tests::a_configuration_comes_back_with_the_user_space_range ... ok
test hle::d3d12_xs::tests::a_depth_target_drops_unordered_access_for_the_host ... ok
test hle::d3d12_xs::tests::a_format_86_target_view_carries_the_stand_in ... ok
test hle::d3d12_xs::tests::a_list_and_allocator_kind_mismatch_names_both ... ok
test hle::d3d12_xs::tests::a_met_wait_passes_and_an_unmet_wait_is_named ... ok
test hle::d3d12_xs::tests::a_null_configuration_is_invalid ... ok
test hle::d3d12_xs::tests::a_null_or_foreign_allocator_is_refused_before_the_host ... ok
test hle::d3d12_xs::tests::a_placed_heap_record_translates_its_cpu_handle ... ok
test hle::d3d12_xs::tests::a_placed_view_copy_writes_only_the_32_byte_slot ... ok
test hle::d3d12_xs::tests::a_placed_view_reads_the_resource_record_not_the_view ... ok
test hle::d3d12_xs::tests::a_present_requires_a_direct_queue ... ok
test hle::d3d12_xs::tests::a_refused_target_names_the_format_and_its_stand_in ... ok
test hle::d3d12_xs::tests::a_scheduled_offset_is_recorded_for_its_kind ... ok
test hle::d3d12_xs::tests::a_submit_runs_only_closed_known_lists ... ok
test hle::d3d12_xs::tests::a_uav_call_passes_resource_counter_desc_then_handle_and_writes_the_shadow ... ok
test hle::d3d12_xs::tests::allocation_for_a_format_86_target_is_computed_from_the_stand_in ... ok
test hle::d3d12_xs::tests::allocation_info2_packs_each_resource_and_total ... ok
test hle::d3d12_xs::tests::allocators_use_the_same_kind_table_as_queues ... ok
test hle::d3d12_xs::tests::command_signature_slot_refuses_a_null_description_or_output ... ok
test hle::d3d12_xs::tests::command_signature_slot_refuses_bad_records_before_checking_for_a_host ... ok
test hle::d3d12_xs::tests::command_signature_slot_sends_each_observed_shape_to_host_slot_41 ... ok
test hle::d3d12_xs::tests::compute_constants_refuse_an_overflowing_span_before_the_host ... ok
test hle::d3d12_xs::tests::console_list_flags_are_decoded_without_passing_the_unknown_bits ... ok
test hle::d3d12_xs::tests::console_output_slot_21_maps_to_host_display_modes ... ok
test hle::d3d12_xs::tests::console_queue_kinds_map_to_the_host_list_types ... ok
test hle::d3d12_xs::tests::console_queue_slot_16_signals_without_overwriting_the_fence_header ... ok
test hle::d3d12_xs::tests::console_queue_slot_18_writes_the_host_timestamp_frequency ... ok
test hle::d3d12_xs::tests::console_queue_slots_26_and_28_copy_the_description ... ok
test hle::d3d12_xs::tests::console_queue_unsupported_methods_are_named_missing ... ok
test hle::d3d12_xs::tests::console_root_signature_flags_are_dropped ... ok
test hle::d3d12_xs::tests::console_slot_127_calls_create_committed_resource3_in_order ... ok
test hle::d3d12_xs::tests::console_slot_127_falls_back_to_committed_resource_in_common ... ok
test hle::d3d12_xs::tests::console_target_formats_have_explicit_stand_ins ... ok
test hle::d3d12_xs::tests::constant_buffer_sizes_are_whole_256s_and_capped_at_64_kib ... ok
test hle::d3d12_xs::tests::constant_upload_refresh_reuses_the_same_upload_across_two_submits ... ok
test hle::d3d12_xs::tests::create_committed_resource_forwards_and_wraps_the_host_resource ... ok
test hle::d3d12_xs::tests::create_query_heap_forwards_the_host_object ... ok
test hle::d3d12_xs::tests::custom_heap_properties_are_custom_and_cpu_visible ... ok
test hle::d3d12_xs::tests::custom_heap_properties_tolerate_a_null_output ... ok
test hle::d3d12_xs::tests::device_creation_rejects_null_arguments ... ok
test hle::d3d12_xs::tests::device_creation_returns_the_boot_device ... ok
test hle::d3d12_xs::tests::frame_intervals_default_to_sixty_hertz ... ok
test hle::d3d12_xs::tests::frame_statistics_report_zero_without_a_host_statistic ... ok
test hle::d3d12_xs::tests::host_descriptions_clean_the_console_layout_and_flags ... ok
test hle::d3d12_xs::tests::list_heaps_refuses_a_hostile_pointer_by_name_without_a_host_call ... ok
test hle::d3d12_xs::tests::list_pipeline_refuses_a_hostile_pointer_by_name_without_a_host_call ... ok
test hle::d3d12_xs::tests::list_probe_slot_refuses_hostile_pointers_by_name_without_a_host_call ... ok
test hle::d3d12_xs::tests::list_state_and_barriers_reach_the_host ... ok
test hle::d3d12_xs::tests::reads_the_console_compute_head ... ok
test hle::d3d12_xs::tests::resource_flags_decide_the_placement_class ... ok
test hle::d3d12_xs::tests::the_compute_pipeline_slot_is_62 ... ok
test hle::d3d12_xs::tests::the_configuration_has_the_console_layout ... ok
test hle::d3d12_xs::tests::the_console_depth_format_53_hosts_as_the_typed_depth_pair ... ok
test hle::d3d12_xs::tests::the_console_heap_description_is_the_host_layout ... ok
test hle::d3d12_xs::tests::the_console_list_description_is_the_documented_layout ... ok
test hle::d3d12_xs::tests::the_console_prefixes_are_where_the_title_reads_them ... ok
test hle::d3d12_xs::tests::the_console_queue_description_is_the_documented_layout ... ok
test hle::d3d12_xs::tests::the_console_resource_description_is_fifty_six_bytes ... ok
test hle::d3d12_xs::tests::the_exports_have_claims ... ok
test hle::d3d12_xs::tests::the_host_view_heap_caps_at_one_million ... ok
test hle::d3d12_xs::tests::the_instrument_allocator_creation_fails_by_name ... ok
test hle::d3d12_xs::tests::the_instrument_console_queue_creation_fails_by_name ... ok
test hle::d3d12_xs::tests::the_instrument_fence_creation_fails_by_name ... ok
test hle::d3d12_xs::tests::the_instrument_heap_creation_fails_by_name ... ok
test hle::d3d12_xs::tests::the_instrument_increment_size_is_zero_not_a_stride ... ok
test hle::d3d12_xs::tests::the_instrument_placed_resource_is_not_faked ... ok
test hle::d3d12_xs::tests::the_instrument_queue_creation_fails_by_name ... ok
test hle::d3d12_xs::tests::the_pc_device_slots_are_the_sdk_order ... ok
test hle::d3d12_xs::tests::the_pc_list_clear_and_query_slots_are_the_sdk_order ... ok
test hle::d3d12_xs::tests::the_pool_end_deviation_allows_only_a_committed_exact_end ... ok
```

## Gates

```text
$ cargo fmt --all -- --check
(no output; exit 0)

$ cargo clippy -p riptide-loader --all-targets -- -D warnings
    Finished `dev` profile [unoptimized + debuginfo] target(s) in 6.47s
exit 0

$ pwsh -NoProfile -File tools/evidence-index.ps1 -Check -Strict
docs/evidence/INDEX.md is up to date

$ pwsh -NoProfile -File tools/evidence-check.ps1 -Changed upstream/master -Strict
checked 1 evidence files in strict mode (changed since upstream/master); 0 missing
```

## Scope proof

The complete diff touches only the test-only helper, the trace call lines, the
evidence file and the generated index:

```text
crates/riptide-loader/src/hle/d3d12_xs.rs              | 32 +++++++++++++++++++++++++++++++
crates/riptide-loader/src/hle/d3d12_xs/test_support.rs | 15 +++++++++++++++
docs/evidence/2026-12-04/2026-12-04-d3d12-xs-call-order-slice0.md | new
docs/evidence/INDEX.md                                | 1 +
```

`git diff upstream/master...HEAD -- crates/riptide-loader/src/hle/d3d12_xs.rs`
shows three added lines for the module declaration and 29 added
`super::test_support::fake_call("...")` lines, all inside the `#[cfg(test)]`
region. No production line changed. No test body, name, argument or assertion
changed. `test_support.rs` is declared with `#[cfg(test)] mod test_support;`
and is not compiled for a production build.

## Rules kept

- No title instance was launched; no game data, no GPU.
- No DRM circumvention and no secrets.
- Claim #713, issue #453 and the plan PR #715 are referenced; the plan file is
  unchanged in this branch.
- The change is one test-only commit. It is not merged; the PR targets
  `Nixitov:master`.
