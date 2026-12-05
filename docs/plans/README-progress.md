# README progress: Phase 1 research

Status: **Implemented.** The Phase 2 follow-up (generator, SVG, README block, workflow)
shipped after this plan and supersedes its deferral: `tools/progress.py` generates
`docs/status.svg` and the README block and provides `--check`, and
`.github/workflows/dashboard.yml:33-36` runs it through `tools/dashboard-commit.sh:77-78`.
The generated block is at `README.md:19-24`.

The Phase 1 rationale below is kept as the historical record for #288. The Phase 2
section records what shipped.

## Problem

The README headline numbers are hand-edited and drift: it said **48** host PSOs while
the default path was **53**. The only generated block is the 7-day PR/issue list
(`tools/dashboard.py` + `.github/workflows/dashboard.yml`). We need one source, one
generator and one image that is readable on a phone without hiding what is not done.

## Options

| option | good | bad | decision |
|---|---|---|---|
| Dynamic badge (shields.io endpoint or JSON) | trivial to embed; no committed asset | depends on a third party at view time; can fail on the Codeberg mirror; no control over layout or the caveat | reject as the primary |
| Generated SVG committed to the repo | works on GitHub and Codeberg; diffable; no runtime dependency; full layout control; the existing dashboard Action can refresh it | adds a generated binary-ish file and a stale check | **choose** |
| GitHub Projects / roadmap | rich source | not embeddable in a README | reject |
| Mermaid / chart stack | already familiar | the ask is one image, not more graphs; mobile readability and theme handling are worse | reject |

The committed SVG is the only option that is both a single image and independent of
the viewer at view time. The badge can remain an optional line outside the image, but
it is not the source of truth and must not be the only progress view.

## Denominator: seven milestone signals

A percentage is only honest if the denominator is written down. Use **one binary
signal per milestone** (N0-N6), not PR count, line count, test count or a guessed
effort weight. Each signal has exactly one state:

- `done` - the milestone's stated acceptance is met on the current master;
- `partial` - work is merged or running, but acceptance is not met;
- `not-started` - no accepted slice on the path.

The image has three groups: `done`, `partial`, `not-started`. The headline percentage
is `done / 7`, and the caveat line says how many are partial. `partial` is deliberately
not converted into a fraction; that would require invented weights. The signal table
is the only definition of "done":

| signal | done means |
|---|---|
| N0 boot | the title boots through our loader to a real host device and queue |
| N1 allocator | the page model matches the captured page directory and the budget profiles pass |
| N2 ring | the title's ring heap is placed at the captured addresses with no copy fallback |
| N3 AOT pack | the shader/PSO pack is consumed by the live path and the captured pipelines resolve or have named misses |
| N4 replay | the captured frame replays with zero debug-layer errors and a matching image |
| N5 live swapchain | the title presents through our swapchain for 10 minutes without device removal or an unhandled fault |
| N6 polish | 1440p internal target, RT on, 30-40 fps median in the documented route, under the 8 GB cap |

**Explicitly not counted:** a merged PR, a commit, a test count, a line count, a PSO
that only exists in a probe, and a draw that is not a real title draw. The headline
numbers (53 PSOs today, 0 draws/binds/presents) are context under the bar, not the
percentage.

This denominator is intentionally coarse. It is defensible from `docs/PLAN.md` and it
cannot be inflated by activity. If the maintainer wants a finer denominator later, the
change must be a reviewed edit to the signal table, not a silent weight.

## Descriptive sub-signals

`docs/STATUS.md` may carry an optional `[progress.detail]` table with one short string
per milestone. These strings are **descriptive only**: they render as muted notes under
the milestone state and never contribute to `done/7`, the percentage, or the
`done/partial/not-started` counts. Missing entries render nothing; an unknown milestone,
a non-string, a newline, or a value over 64 characters is a hard error in
`tools/progress.py`. The detail line is context for the reader, not a second score.

## Source of truth

**`docs/STATUS.md` remains the single source of truth.** It already carries the live
counters and the milestone evidence. Add one small machine-readable block near the top,
for example:

```toml
# README progress signals; the generator reads this block, never the prose.
[progress]
psos = 53
draws = 0
presents = 0
tests = "not measured"

[progress.milestones]
N0 = "done"
N1 = "partial"
N2 = "partial"
N3 = "partial"
N4 = "not-started"
N5 = "not-started"
N6 = "not-started"
```

The block is part of the status update, not the README. The snapshot date is not in the
block; the workflow passes the date of the last commit touching `docs/STATUS.md`
(`git log -1 --format=%ct -- docs/STATUS.md`, converted with `date -u` to `YYYY-MM-DD`), and a local run without it falls back to
today. This keeps `--check` deterministic. The generator validates every
milestone is present, every state is one of the three, the evidence link exists, and
the counters are integers or explicitly `"not measured"`. Missing or unparsable data
is a **hard failure**, never a zero.

No new hand-maintained JSON/TOML file is needed. If a generated companion file is used
for the SVG input, it must be written by `tools/progress.py` from this block; it is not
edited by hand.

## Refresh path

Extend the existing `.github/workflows/dashboard.yml`, do not add a second workflow:

1. the existing daily cron and every push to master run the dashboard;
2. the same job runs `tools/progress.py --check` (or `--update` on the bot commit);
3. the job regenerates `docs/status.svg` and the marked README block;
4. it commits only when the generated files changed, with the same bot identity as the
   dashboard;
5. a stale `--check` exits non-zero, so a source edit without a regenerated SVG fails
   loudly.

The README keeps two marker pairs: the existing dashboard block and a new progress
image block. The prose around the image must not repeat the counters, so there is no
second place to drift.

## Mobile and accessibility contract

- One SVG, `viewBox="0 0 640 360"` or similar, max width 640 px; it scales down to
  360 px without text smaller than the body text.
- Large type: one percentage, one bar per milestone, three headline numbers, snapshot
  date. No tables, per-PR lists or charts.
- Light/dark via `prefers-color-scheme` inside the SVG; no transparent text.
- `role="img"`, `<title>` and `<desc>`; a one-line Markdown text fallback under the
  image repeats the percentage and the three counters in plain text.
- Color is not the only channel: each milestone bar has a text state.

## Phase 2 implementation (shipped)

- `tools/progress.py` (stdlib): read the STATUS block, validate it, render SVG and the
  README block; the default mode writes them and `--check` fails when either is stale.
- `tools/progress.test.py`: parsing and rendering tests for the full and empty states,
  missing or malformed input, the detail table, the README block, the snapshot date,
  and the phone-sized accessible SVG (22 tests).
- The SVG, README markers/fallback, and `dashboard.yml` extension shipped; the workflow
  passes the STATUS commit date and commits only regenerated files.
- Every hand-edited headline number was removed from README prose.

## Recommendation

Choose the **committed generated SVG** with the **seven-signal, STATUS-backed**
denominator. It is boring, auditable, works on both mirrors, and the only "percentage"
is defined in one table rather than inferred from activity.
