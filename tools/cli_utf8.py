"""Keep CLI output readable when stdout is redirected on a legacy code page.

A few tools print user-supplied paths or ids. When stdout is a pipe or a file,
Python picks the process encoding from the environment or the ANSI code page;
a path with a character outside that code page raises UnicodeEncodeError in
the middle of a report. Call ``configure_utf8_stdio`` at the start of ``main``,
before parsing arguments or printing anything.
"""

import sys


def configure_utf8_stdio(*, newline=None):
    """Reconfigure stdout and stderr to UTF-8 with backslashreplace.

    ``newline`` is forwarded to stdout only, so a caller that needs stable LF
    output keeps that behaviour without changing stderr. Both streams keep the
    backslashreplace handler for characters UTF-8 itself cannot represent.
    """
    if hasattr(sys.stdout, "reconfigure"):
        sys.stdout.reconfigure(
            encoding="utf-8", errors="backslashreplace", newline=newline
        )
    if hasattr(sys.stderr, "reconfigure"):
        sys.stderr.reconfigure(encoding="utf-8", errors="backslashreplace")
