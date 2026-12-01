#!/usr/bin/env python3
"""Fails when a workflow runs an action from a ref that can move.

A tag or branch such as `actions/checkout@v7` is resolved when the job starts,
so whoever controls the action can change what this repository runs, with its
token and secrets, without a commit here. Every `uses:` in
.github/workflows must name a commit instead, with the tag kept beside it for
people to read:

    uses: actions/checkout@3d3c42e5aac5ba805825da76410c181273ba90b1 # v7

A local action (`uses: ./path`) is read from this checkout, so it is its own
pin. Reusable workflows (`uses: owner/repo/.github/workflows/x.yml@ref`) are
checked the same way: they run with this repository's secrets and the
permissions the job gives them.
"""

import os
import re
import sys
from pathlib import Path

WORKFLOWS = ".github/workflows"
PINNED = re.compile(r"[^@\s]+@[0-9a-f]{40}")
# A step's `uses:` key at the start of a line, written as a block mapping or
# inside a flow mapping (`- {uses: actions/checkout@v7}`).
USES = re.compile(r"^\s*(?:-\s+)?(?:\{\s*)?uses\s*:\s*(?P<ref>\S+)")
# A block scalar's lines are script text, not YAML, so a shell line that begins
# with "uses:" must not be read as a step.
BLOCK = re.compile(r"^\s*(?:-\s+)?[\w.-]+:\s*[|>][0-9+-]*\s*$")


def pinned(ref):
    """True for a local action and for a full commit SHA, never for a tag or branch."""
    return ref.startswith("./") or PINNED.fullmatch(ref) is not None


def problems(files):
    """Returns (path, line, ref) for every `uses:` in {path: text} that can move."""
    found = []
    for path, text in sorted(files.items()):
        block = None
        for number, line in enumerate(text.splitlines(), 1):
            indent = len(line) - len(line.lstrip())
            if block is not None:
                if not line.strip() or indent > block:
                    continue
                block = None
            if BLOCK.match(line):
                block = indent
                continue
            match = USES.match(line)
            if match is None:
                continue
            ref = match.group("ref").strip("\"'").rstrip(",}")
            if not pinned(ref):
                found.append((path, number, ref))
    return found


def workflow_files(root):
    """Returns {path: text} for every workflow GitHub reads: .yml and .yaml alike."""
    directory = root / WORKFLOWS
    return {
        path.relative_to(root).as_posix(): path.read_text()
        for path in sorted([*directory.glob("*.yml"), *directory.glob("*.yaml")])
    }


def main():
    found = problems(workflow_files(Path(__file__).resolve().parents[2]))
    for path, line, ref in found:
        if os.environ.get("GITHUB_ACTIONS"):
            print(f"::error file={path},line={line}::{ref} is not pinned to a commit")
        else:
            print(f"{path}:{line}: {ref}")
    if found:
        print(
            "Pin every action and reusable workflow to a full commit SHA and keep the tag in a comment next "
            "to it: uses: owner/repo@<40 hex digits> # v1. A local ./action needs no pin. A tag or branch "
            "can be moved under a release that already ran."
        )
    return 1 if found else 0


if __name__ == "__main__":
    sys.exit(main())
