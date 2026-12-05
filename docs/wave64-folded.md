# Wave64 Folded

Console wave64 compute programs on hosts of 32-lane waves.

- **Compute-only**: folding only applies to `HwStage::Cs` wave64 programs. The `fold` function (`fold.rs:1552-1561`) rejects anything that is not a wave64 compute program (`StageIo::Cs` + `HwStage::Cs` + `wave64`).
- **32-lane hosts**: each host lane runs two console lanes (`fold.rs:1-36`). A host wave represents one console wave, so group barriers, LDS and thread-group information are the console's as-is.
- **Opt-in**: enabled via `VICTORY_WAVE_FOLDED=1` (`enabled()`, `fold.rs:55-63`). Off by default: on many cards folded programs cost so much card time that play fell to a few fps, and foliage flickered on some cards.
- **Shader cache**: the shader cache keys on this flag, since folded and non-folded programs produce different compiled forms.