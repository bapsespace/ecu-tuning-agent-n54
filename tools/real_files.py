"""Where the real files are, for the comparison tools: read from environment variables, checked before anything runs.

    N54_TUNING_DIR     folder with bins and XDFs
    N54_LOGS_DIR       folder with the logs (CSV); the revision of a log is the two digits after the first dot in its name
    TP4L_DIR           the author's earlier Python program (not published)
    N54_XDF            the XDF of the tune
    N54_BIN            one bin (logs_compare.py)
    N54_EXPECTED       JSON file with the numbers expected on the real files (not published)
    N54_BIN_<number>   the bin of each revision that N54_EXPECTED lists under "revisions"

The last two, N54_XDF and N54_LOGS_DIR are also what crates/tune-rules/tests/reference.rs needs. Give full paths.
`cargo test` can take them from `[env]` in .cargo/config.toml (untracked); Python does not see those.
"""
import os
import sys
from pathlib import Path


def need(name, code, folder=False):
    """The path in this variable. Unset, or nothing there: says so and leaves with `code`."""
    text = os.environ.get(name)
    if not text:
        leave(f"{name} is not set (see tools/real_files.py)", code)
    path = Path(text)
    if not (path.is_dir() if folder else path.is_file()):
        leave(f"{name}: no such {'folder' if folder else 'file'}: {path}", code)
    return path


def leave(why, code):
    print(f"skipped: {why}", file=sys.stderr)
    sys.exit(code)
