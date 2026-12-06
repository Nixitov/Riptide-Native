# Process

Read this and `NEXT.md` at the start of every turn. They are the memory that survives a
compaction.

## Decisions

1. **Never use a blocking question dialog.** Do not use the `question` tool or an
   OpenChamber answer page to ask the maintainer. A dialog stopped this project for hours
   while the maintainer slept.
2. **A decision that needs a human goes in `docs/REQUESTS.md`.** Each block has the
   question, the options, the recommendation, what each option costs, and what happens if
   no answer arrives - usually "take the recommendation, labelled".
3. **Take reversible, cheap recommendations.** When the recommended option is reversible
   and cheap, do it, label it (`DECISION-DEFAULT` in the log and a line in
   `docs/REQUESTS.md`), and continue. The maintainer overrides later; they do not unblock
   the work at 4am.
4. **No silent choices.** A default is written down and named, never implied.

## Claims

No work without a claim. A claim is a GitHub issue labelled `claim`, titled
`[claim] ...`, or carrying an assignee, as defined in
[`tools/claim_state.py`](tools/claim_state.py); it is the only thing that stops two
sessions from analysing the same slice. The protocol is pinned in issue #12.

- **At the start of every turn, read the open claims:**
  `gh issue list --state open --json number,title,labels,assignees` and inspect every
  issue labelled `claim`, titled `[claim] ...`, or carrying an assignee.
  `tools/claims.ps1` prints the same table and adds the missing `claim` label to a
  title-only claim.
- **Before a new slice, open a claim issue** titled `[claim] <scope>`, labelled `claim`,
  with Owner, Status, Scope, Files, Acceptance, Stop condition and Related. Put the
  claim number in `NEXT.md`.
- **Keep the claim status current** while it runs; close it when the slice lands, or
  mark it `abandoned` and name the issue/PR that killed it.
- Reference the claim in the commit or PR (`Refs #N`). The main session claims its
  slices the same way contributors do.
- The contributor's claim #14 (slot 41 / PR #8) is theirs; do not start that slice.

## Launching and data

- One title instance. Check `public-v082/tools/game.lock`; create it new; never remove
  another tool's lock.
- Launch only through `tools/run-bounded.ps1`.
- No game files, game-derived binaries or assets in this repository. The title path is
  supplied at runtime.
- No DRM circumvention.
