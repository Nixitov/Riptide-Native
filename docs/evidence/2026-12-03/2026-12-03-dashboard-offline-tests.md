# Offline dashboard tests (#571, claim #600)

The tests use synthetic search results and a synthetic token. They do not
call GitHub or require credentials. They check the dashboard totals, newest
first ordering, bracket escaping in titles, and the overflow line. They also
check that the CLI exits with status 2 if a temporary README has no dashboard
markers and that its bytes do not change.

## Verification

```sh
TMPDIR=/arboretum python3 tools/dashboard.test.py
```

Output (exit status 0):

```text
..
----------------------------------------------------------------------
Ran 2 tests in 0.003s

OK
```
