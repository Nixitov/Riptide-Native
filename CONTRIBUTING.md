# Contributing

## The three rules

1. **No game files, game-derived binaries or assets.** Everything the renderer needs
   from the title is supplied by the user at runtime or produced locally into a path
   outside this repository. A pull request that adds a `.bin`, `.xvd`, extracted
   texture, shader dump, frame capture or screenshot containing title content is
   rejected. Logs with addresses and counts are fine; dumps of title memory are not.
2. **No DRM circumvention.** Do not add code whose purpose is to break copy
   protection. Loading a user-supplied executable for interoperability is the scope;
   anything beyond that is out.
3. **Every merged change carries an evidence line.** The commit message or the PR
   description says how the change was verified: a command and its output, a test
   name, or a log path under `docs/evidence/`. "Should work" is not evidence.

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

1. Read `NEXT.md`, `PROCESS.md` and `docs/STATUS.md`.
2. **Check the claims before you pick anything:**
   `powershell -File tools/claims.ps1` (or
   `gh issue list --state open --json number,title,labels` and inspect every issue
   labelled `claim`). A claimed slice or file belongs to its owner; do not start it.
   Comment on their claim instead.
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

## Evidence discipline

Every claim in a document, commit or PR needs one of:

- a `file:line` in this repository or a cited reference repository (`path:line`),
- a commit hash,
- a log path plus the exact command and date that produced it,
- a primary external source (URL and date) for an API fact.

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
