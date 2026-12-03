# Pack-backed pipeline source (#365)

```text
cargo test -q -p riptide-render --test pso source_ -- --nocapture
builds=20 blob_hashes=2 entries=2
```

The test builds a compute PSO and a graphics PSO ten times each from one
synthetic pack. It checks that the reader starts with zero blob hashes, then
has two blob hashes and ten hits for each stage. The fake device checks the
shader bytes and the supplied PSO state. A separate test passes both VS and PS
bytes to one graphics PSO. No GPU is used.

- An unknown key produces `SourceError::Miss`. A known key hash with the
  wrong stage produces `SourceError::StageMismatch`, as does a stage argument
  that differs from the key's stage. Neither error calls the device.
- After a byte in the CS blob is changed, the reader still opens the pack.
  The CS build returns `SourceError::BlobHashMismatch` with that key and entry
  index, without calling the device. The VS build from the same reader succeeds.
