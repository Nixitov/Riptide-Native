# Contributing

## The three rules

1. **No game files, game-derived binaries or assets.** Everything the renderer needs
   from the title is supplied by the user at runtime or produced locally into a path
   outside this repository. A pull request that adds a `.bin`, `.xvd`, extracted
   texture, shader dump, frame capture or screenshot containing title content is
   rejected. `python tools/payload-guard.py --diff-from <base-rev>` checks a branch
   for the named payload extensions, files over 5 MB and renamed PE or archive
   blobs; CI runs its self-test and scans each PR's changed files. Logs with
   addresses and counts are fine; dumps of title memory are not.
2. **No DRM circumvention.** Do not add code whose purpose is to break copy
   protection. Loading a user-supplied executable for interoperability is the scope;
   anything beyond that is out.
3. **Every merged change carries an evidence line.** The commit message or the PR
   description says how the change was verified: a command and its output, a test
   name, or a log path under `docs/evidence/`. "Should work" is not evidence.

## Agent process

Read [`docs/agent-process.md`](docs/agent-process.md) before a risky step and after any
context summary. It names the skill to load and the evidence required before a
completion claim.

## Build

Prerequisites: Windows 10/11 x64, Rust 1.98.1 (see `rust-toolchain.toml`), a D3D12
capable GPU and the Windows SDK.

```powershell
cargo build --locked
cargo test --workspace
```

The first milestone does not need the game. Later milestones that do need it will say
so in `NEXT.md`; never launch the title while another session holds the measurement
lock (`C:\Users\Nix\Desktop\play-riptide.ps1` and the tools in `public-v082\tools`
document it).

## Linux (Proton) local runs

Install the repository's Rust toolchain, the `x86_64-pc-windows-gnu` Rust target,
a MinGW-w64 cross linker, and Proton Experimental. The script uses Bash, GNU
coreutils, `setsid`, `pgrep`, and Bubblewrap (`bwrap`). Headless runs also need
Xvfb, `xvfb-run`, and `xauth`. If you cannot use Bubblewrap, pass `--no-sandbox`.
Use a dedicated Wine prefix with `G:` and `T:` free and `Z:` mapped to `/`. The
script initializes a new prefix if needed. Give each run a new cache directory
outside the checkout.

```bash
tools/run-bounded-proton.sh --exe "$TITLE_DIR/game_scarlett_master.exe" \
    --prefix "$HOME/.local/share/riptide/proton-prefix" \
    --cache "$HOME/.cache/riptide/run-1" --real-device --headless
```

Run only one title instance at a time. Label these results **local Proton**.
They do not count as the gated run in [PROCESS.md](PROCESS.md).

## Picking a task

1. Read `NEXT.md`, `PROCESS.md` and `docs/STATUS.md`; the vocabulary is in
   [`docs/glossary.md`](docs/glossary.md).
2. **Check the claims before you pick anything:**
   `powershell -File tools/claims.ps1` (or
   `gh issue list --state open --json number,title,labels,assignees` and inspect
   every issue labelled `claim`, titled `[claim] ...`, or carrying an assignee).
   A claim is labelled `claim`, titled `[claim] ...`, or has at least one assignee,
   and `tools/claims.ps1` and `tools/claim-conflicts.py` share that rule.
   A claimed slice or file belongs to its owner; do not start it. Comment on
   their claim instead. The tool adds the `claim` label when a title has the
   `[claim]` prefix but the label is missing.
   A pull request must close the issue it claims. Run
   `python tools/claim-conflicts.py --pr <n>` to print each issue the PR closes
   with its claim owner, the PR author and `OK` or `CONFLICT`; a PR with no
   `Closes #N` (also `Fixes` or `Resolves`) prints `NO-CLOSE`. `--check` audits
   the open PR set and exits 1 on either row; `--allow <pr>` keeps a row visible
   as `allowed` for a maintainer hand-off. Close the claim when its parent lands:
   `python tools/stale-claims.py --check` prints every open claim with its
   parent, the parent's state and `OK`, `STALE` or `UNKNOWN`, exits 1 on a
   `STALE` parent, and never closes anything. CI runs both `--check` commands as
   advisory steps.
3. Pick an unclaimed, open issue labelled `good first issue` (bounded, offline,
   testable without the game) or the current milestone's next unchecked task in
   `docs/PLAN.md`.
4. Open a claim issue before starting the work: title `[claim] <scope>`, label `claim`,
   body with Owner, Status, Scope, Files, Acceptance, Stop condition and Related.
   (Protocol and the claim template: issue #12 and `PROCESS.md`.)
5. Comment on the issue with the approach and the evidence you intend to produce.
6. Keep the change to one milestone. If it needs a new architectural decision, write
   an ADR in `docs/decisions/` first. Close the claim when the slice lands, or mark it
   `abandoned` with the issue/PR that killed it.

## Start here if you do not have the title

Most of this tree builds, tests and documents without the game. Issues labelled
`evidence` need the exact user-supplied build, this machine and the measurement lock,
so they are not a remote first task.

Good offline first tasks:

- `good first issue` issues - bounded and testable with `cargo test`.
- CI: build, test and clippy on `windows-latest`.
- Tests for `riptide-mem` and `riptide-pe` that use synthetic buffers.
- Documentation that cites `file:line` from this tree.

Changes to the live renderer (`crates/riptide-loader/src/hle/d3d12_xs.rs` and
`hle/xmem.rs`) should wait for the current session to leave those files, or be
coordinated in the issue first: the evidence for a live path only exists after a
bounded run.

## If you have your own copy of the title

Issues labelled `needs-live` and `evidence` are open to you. They were written around
this machine's single instance, but nothing about them is maintainer-only: the build in
[Build](#build) runs the title you supply, and `tools/run-bounded.ps1` bounds the run.
What stays central is the review: your run proves the mechanism, and the maintainer
re-runs the acceptance before merge. The launcher, lock, gate and counter details are
in [the live-run guide](docs/live-runs.md).

The rules that do not change:

- **Never commit game files, dumps or frame captures.** Evidence is logs, counters,
  hashes and text; `tools/payload-guard.py` enforces the extensions and the size cap in CI.
- **Do not paste title memory.** Keep the address and the count, never the bytes.
- **One instance per machine.** Do not run two copies at once, and honour a lock file if
  the harness writes one.
- **Say which build you ran.** The evidence header needs `host:` and `command:`; a run on
  a different game version is a different measurement, so record the version.
- **Claim before you run.** Two people running the same bounded capture is the one waste
  this board cannot recover; `tools/claims.ps1` is the check.

Without the title, the section above is your path, and it covers most of the work.

## Evidence discipline

Every claim in a document, commit or PR needs one of:

- a `file:line` in this repository or a cited reference repository (`path:line`),
- a commit hash,
- a log path plus the exact command and date that produced it,
- a primary external source (URL and date) for an API fact.

The `path:line` references are mechanical where they can be:
`python tools/citation-check.py` checks `path:line` and `path:line-line` citations in
`docs/specs/instructions/INDEX.md`, `docs/glossary.md` and `docs/plans/*.md`. A path
that does not exist, a line past the end of the file, and a blank single-line target
are named errors; `--path <file>` checks one file. It exits 1 on an unlisted problem
and on a stale allowlist entry. `docs/citation-allowlist.txt` holds the known
branch-relative references; `--write-allowlist` regenerates it, and the list can only
shrink. It does not judge whether the cited line says the right thing.

A claim that something never happens also needs the
[capped-log rule](docs/agent-process.md): an uncapped aggregate over the whole window,
not the absence of lines in a capped trace.

If you cannot verify something, write **UNVERIFIED** next to it. Do not round a
measurement into a claim. When a later measurement contradicts an earlier one, append
a correction to `docs/journal.md`; never silently rewrite an entry.

## Code style

- Rust 2024 edition, `rustfmt`, `clippy` clean for new code.
- One responsibility per module. New subsystems get a short doc comment that says what
  they own and what they do not.
- No `unwrap()` on runtime data paths; return a typed error with the offending address
  or offset.
- Tests that need the title are `#[ignore]` and documented; tests that need only a
  synthetic buffer run in CI.

## Commits

Conventional Commits, one logical change per commit. Example:

```
feat(n1): decode pages.txt into a page directory

Evidence: cargo test -p riptide-mem --test pages
docs/evidence/2026-12-02/2026-12-02-pages-decode.log
```

## Before you mark a PR ready

If your change produces a new measurement worth showing, publish a `## Counters` block in `docs/evidence/` (see [where the headline comes from](docs/evidence/README.md#where-the-readme-headline-comes-from)); do not edit the `[progress]` table in `docs/STATUS.md`.

If your change touches `docs/STATUS.md`, refresh the generated dashboard before you
push. The dashboard job runs `bash tools/dashboard-commit.sh`, which runs these three
generators; run them from the repository root and commit the regenerated `README.md`
and `docs/status.svg` with the status change:

```bash
python3 tools/dashboard.py --readme README.md
SNAPSHOT_DATE=$(date -u -d "@$(git log -1 --format=%ct -- docs/STATUS.md)" +%F)
python3 tools/status-refresh.py --snapshot-date "$SNAPSHOT_DATE"
python3 tools/progress.py --status docs/STATUS.md --svg docs/status.svg --readme README.md --snapshot-date "$SNAPSHOT_DATE"
```

On Windows, use the PowerShell form. It works in both Windows PowerShell 5.1 and
PowerShell 7; `Get-Date -AsUTC` exists only in PowerShell 7:

```powershell
$SNAPSHOT_DATE = [datetimeoffset]::Parse((git log -1 --format=%cI -- docs/STATUS.md)).UtcDateTime.ToString('yyyy-MM-dd')
python tools/dashboard.py --readme README.md
python tools/status-refresh.py --snapshot-date $SNAPSHOT_DATE
python tools/progress.py --status docs/STATUS.md --svg docs/status.svg --readme README.md --snapshot-date $SNAPSHOT_DATE
```

`SNAPSHOT_DATE` is the commit date of `docs/STATUS.md`, not today's date. A local run
without it falls back to today and writes a different snapshot. The `linux` job runs
`progress.py --check` and fails with `progress: docs/status.svg is stale` or
`progress: README.md progress block is stale` when the generated files are behind.

The first CI run on a pull request from a fork waits for a maintainer to approve it.
Until then the run shows `action_required` and the pull request reports no checks.
That is an approval wait, not a failure in your branch: say in the pull request that
the first run is waiting for maintainer approval instead of guessing at the cause.
#929 (run 47550580639) is an example.

## Reporting a security or legal issue

Do not open a public issue for a legal takedown notice or a copy-protection concern.
Contact the maintainer directly.

## Asking for access or a long run

Do not use a blocking question dialog. Append a block to `docs/REQUESTS.md` saying
what you want to do, why, what it costs, what you will do if refused, and the exact
command. End the turn normally; the coordinator reads completed turns and answers in
the next prompt. The title launcher is mechanical: take
`public-v082\tools\game.lock` with `CreateNew`, launch one bounded instance, release
the lock in `finally`, and report the first failure line. If the lock is held, do not
launch.
