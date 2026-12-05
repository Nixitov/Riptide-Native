- What this changes, and the single variable / single module
- `Closes #NNN`
- Evidence line (commit, log path with command, or `file:line`)
- Exact verification command and its result
- **Frozen paths**: This PR does not touch `d3d12_xs.rs`, `d3d12_xs/`, `xgameruntime.rs`, `run.rs`, `native_bind.rs` (or say why it must)
- **Generated files**: If `docs/STATUS.md` changed, `tools/dashboard.py` / `tools/status-refresh.py` / `tools/progress.py` were re-run
- **Self-test**: For `tools/` changes, run tests and show results

*(Rules from [CONTRIBUTING.md:95-106](https://github.com/Nixitov/Riptide-Native/blob/main/CONTRIBUTING.md#L95) and [docs/agent-process.md:13-18](https://github.com/Nixitov/Riptide-Native/blob/main/docs/agent-process.md#L13))*