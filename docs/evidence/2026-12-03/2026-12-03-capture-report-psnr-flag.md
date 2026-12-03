# Capture report rejects contradictory PSNR pass flags (#488)

`capture-report.py` now checks that each non-exact report's pass flag agrees
with its PSNR and threshold. The check allows the six-decimal rounding interval
at the threshold boundary. A report with 20 dB, a 35 dB threshold, and
`pass: true` is rejected with a named error.

Verification:

- `TMPDIR=/arboretum python3 tools/capture-report.test.py` — passed.
- `/arboretum/pwsh/pwsh -NoProfile -File tools/evidence-index.ps1 -Check` — passed after index regeneration.
