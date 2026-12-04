command: TMPDIR=/arboretum cargo test --locked --offline -p riptide-dxil-writer
date: 2026-12-03
host: Linux x86_64; Cargo and Rust 1.98.1; shared build queue
result: RED exited 101 on the pruned phi input. GREEN passed 18 tests with one ignored benchmark. Existing byte goldens passed without changes.

# DXIL writer phi inputs after reachability pruning (#655, claim #657)

The test builds valid in-memory IR with a join block and three predecessors.
One predecessor is unreachable and defines its own incoming value. The two
reachable inputs must keep their values and order after pruning. The test also
checks that two writes of the module produce the same bytes.

Both runs used the command above. RED ran with only the new regression on
base `4844805699cd332f31d15683e353f3ae7b4d58d3`. GREEN ran with the fix
recorded in `54043481380931d34dbc6e1f0f756eec47590390`. These are excerpts from
the Cargo output:

```text
RED (build-92d4b003, exit 101)
test phi_omits_the_incoming_value_from_a_pruned_predecessor ... FAILED
assertion `left != right` failed: use of a void value
  left: 4294967295
 right: 4294967295
test result: FAILED. 4 passed; 1 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.00s

GREEN (build-a6d3fd1b, exit 0)
test tests::written_bytes_unchanged ... ok
test writer_goldens ... ok
test phi_omits_the_incoming_value_from_a_pruned_predecessor ... ok
```

GREEN passed 11 unit tests, one golden test, five round-trip tests, and one
example test. The existing byte golden files did not change.

The fix skips phi inputs from predecessors that the existing reachability pass
already omits. It does not change reachability rules, folded-latch remapping,
validation, binary readers, the ABI, security boundaries, or the loader. The
checks used no GPU, runtime probes, or title data.
