#!/usr/bin/env python3
"""One-off path rewrite for the reusable-stack split (the split record, step 2).

The code-generation config moved its reusable layer under `.code-generation-config/stack/`:
the nine target folders, `scripts/` and the blueprints, except the three history files that
stay in the config-root `_blueprints/` folder (`COORDINATION.md`, `_audit.md`,
`SCAFFOLD_HANDOFF.md`). This script holds the one old-prefix -> new-prefix mapping table and
rewrites the references in every tracked text file, so another branch can run the same rewrite
after moving the tree. A path that already starts with `stack/` is left alone; the three history
files and the exact references to them are preserved.

Resolution rule (check_config.py `resolve()` / `Context.rel()`): a root-anchored
`.code-generation-config/...` path goes through `layer_path()`, which now inserts `stack/`; a
bare relative `inherit_from`/`must_read`/`comment_structure_ref`/`include` path resolves against
the directory of the declaring file, so only the forms that name a moved folder from the config
root are rewritten here. `graphics/` and a generic `scripts/` are deliberately not bare-mapped:
the repo also has a root `scripts/` and a root `graphics/` workspace, and those paths do not
move. The config's own script files are mapped by exact file name.

Usage, from the worktree root:
    python3 .code-generation-config/stack/scripts/migrate_paths.py --dry-run > _migrate_dry_run.txt
    python3 .code-generation-config/stack/scripts/migrate_paths.py --apply

A tracked file that cannot be read, or with --apply written, is named on stderr; the other files
are still processed, the summary still prints, and the exit status is 1.
"""

from __future__ import annotations

import argparse
import errno
import os
import re
import subprocess
import sys
from pathlib import Path

# One mapping table: every old prefix -> new prefix, and which forms of it to rewrite. A bare
# row is the config-relative citation the config writes without the `.code-generation-config/`
# anchor; it never applies inside another path segment or an already-prefixed path.
CONFIG_ROOT_NAME = ".code-generation-config"
OLD = CONFIG_ROOT_NAME + "/"
NEW = CONFIG_ROOT_NAME + "/stack/"

MAPPING = (
    # (old prefix, new prefix, forms): "root" = with the .code-generation-config/ anchor,
    # "bare" = config-relative without it, "both" = both forms.
    (OLD + "_cross_target/",                    NEW + "_cross_target/",                    "both"),
    (OLD + "rust-backend/",                     NEW + "rust-backend/",                     "both"),
    (OLD + "rust-sdk/",                         NEW + "rust-sdk/",                         "both"),
    (OLD + "kotlin-sdk/",                       NEW + "kotlin-sdk/",                       "both"),
    (OLD + "kotlin-app/",                       NEW + "kotlin-app/",                       "both"),
    (OLD + "c-lib/",                            NEW + "c-lib/",                            "both"),
    (OLD + "python-worker/",                    NEW + "python-worker/",                    "both"),
    (OLD + "react-web/",                        NEW + "react-web/",                        "both"),
    (OLD + "graphics/",                         NEW + "graphics/",                         "root"),
    (OLD + "_blueprints/",                      NEW + "_blueprints/",                      "both"),
    (OLD + "scripts/",                          NEW + "scripts/",                          "root"),
    # Bare config-script references; the repo-root scripts/ does not move.
    ("scripts/check_config.py",                 "stack/scripts/check_config.py",           "bare"),
    ("scripts/clean_targets.txt",               "stack/scripts/clean_targets.txt",         "bare"),
    ("scripts/make_explorer.py",                "stack/scripts/make_explorer.py",          "bare"),
    ("scripts/make_structures.py",              "stack/scripts/make_structures.py",        "bare"),
    ("scripts/make_structures_html.py",         "stack/scripts/make_structures_html.py",   "bare"),
    ("scripts/migrate_paths.py",                "stack/scripts/migrate_paths.py",          "bare"),
    ("scripts/serve_config.py",                 "stack/scripts/serve_config.py",           "bare"),
)
# The three history files stay at their old path; their text and every reference to them keep
# the old spelling. They are also skipped as files, so their history is never rewritten.
PRESERVED = (
    CONFIG_ROOT_NAME + "/_blueprints/COORDINATION.md",
    CONFIG_ROOT_NAME + "/_blueprints/_audit.md",
    CONFIG_ROOT_NAME + "/_blueprints/SCAFFOLD_HANDOFF.md",
    "_blueprints/COORDINATION.md",
    "_blueprints/_audit.md",
    "_blueprints/SCAFFOLD_HANDOFF.md",
)
SKIP_FILES = frozenset(("REASONIX.md",) + PRESERVED)
SKIP_DIRS = frozenset((".git", ".reasonix", "__pycache__"))

BOUNDARY = r"(?<![\w./+~-])"
FILE_END = r"""(?=$|[\s`'")\]}>:;,!?#|]|\.(?=\s|$))"""
SENTINEL = "\x00MIGRATE_PRESERVE_%d\x00"


def prefilters():
    """Every old spelling, used to skip lines that cannot contain a moved path."""
    found = set()
    for old, _new, forms in MAPPING:
        if forms in ("root", "both"):
            found.add(old)
        if forms in ("bare", "both"):
            found.add(old[len(CONFIG_ROOT_NAME) + 1:] if old.startswith(CONFIG_ROOT_NAME + "/") else old)
    return tuple(sorted(found, key=len, reverse=True))


PREFILTERS = prefilters()


def repository_root(explicit=None):
    """The worktree root: --root, or the repo above .code-generation-config/stack/scripts."""
    if explicit:
        return Path(explicit).resolve()
    here = Path(__file__).resolve()
    if here.parent.name == "scripts" and here.parent.parent.name == "stack":
        return here.parents[3]
    return Path(
        subprocess.run(
            ["git", "rev-parse", "--show-toplevel"],
            check=True,
            capture_output=True,
            text=True,
        ).stdout.strip()
    )


def tracked_files(root):
    """Every tracked file, relative to the worktree root, as sorted POSIX strings.

    A name that is not UTF-8 keeps its bytes as the file system encoding does, so the file
    still opens; `shown()` writes such a name for the report.
    """
    result = subprocess.run(
        ["git", "-C", str(root), "ls-files", "-z"],
        check=True,
        capture_output=True,
    )
    return sorted(
        os.fsdecode(name)
        for name in result.stdout.split(b"\x00")
        if name
    )


def shown(relative):
    """A tracked name for the report: a byte that is not UTF-8 appears as a \\x escape."""
    return os.fsencode(relative).decode("utf-8", "backslashreplace")


def eligible(relative):
    """False for the history files, the excluded tool files and generated or ignored paths."""
    parts = Path(relative).parts
    if not parts or any(part in SKIP_DIRS for part in parts):
        return False
    return relative not in SKIP_FILES


def contained_file(root, relative):
    """The resolved path of a tracked file, or None when it would leave the worktree.

    A tracked symbolic link names a path, not text to rewrite, and a path whose parent was
    replaced by a link can resolve outside the root; reading or writing either would touch
    a file the repository does not own. A link loop cannot be resolved at all (Python 3.12
    and older raise RuntimeError for it). `root` must already be resolved.
    """
    path = root / relative
    try:
        if path.is_symlink():
            return None
        resolved = path.resolve()
    except (OSError, RuntimeError):
        return None
    if resolved == root or not resolved.is_relative_to(root):
        return None
    return resolved


def patterns():
    """The compiled (expression, old, new) rows, longest old prefix first."""
    rows = []
    for old, new, forms in MAPPING:
        if forms in ("root", "both"):
            rows.append((old, new, False))
        if forms in ("bare", "both"):
            if old.startswith(CONFIG_ROOT_NAME + "/"):
                bare_old = old[len(CONFIG_ROOT_NAME) + 1:]
                bare_new = new[len(CONFIG_ROOT_NAME) + 1:]
            else:
                bare_old, bare_new = old, new
            rows.append((bare_old, bare_new, True))
    # Longest first, so a file-name row wins over a shorter row it contains.
    rows.sort(key=lambda row: len(row[0]), reverse=True)
    compiled = []
    for old, new, bare in rows:
        # Folder rows match prefixes. A file row ends before punctuation or
        # whitespace, never partway through a longer name or another extension.
        end = "" if old.endswith("/") else FILE_END
        expression = re.compile(BOUNDARY + re.escape(old) + end)
        compiled.append((expression, old, new, bare))
    return compiled


def rewrite_line(line, compiled, allow_bare=True):
    """(new_line, replacement_count, pairs) for one line; pairs are the changed old prefixes."""
    if not any(token in line for token in PREFILTERS):
        return line, 0, []
    for index, preserved in enumerate(PRESERVED):
        line = re.sub(BOUNDARY + re.escape(preserved) + FILE_END, SENTINEL % index, line)
    total = 0
    pairs = []
    for expression, old, new, bare in compiled:
        if bare and not allow_bare:
            continue
        line, count = expression.subn(new, line)
        if count:
            total += count
            pairs.append((old, new))
    for index, preserved in enumerate(PRESERVED):
        line = line.replace(SENTINEL % index, preserved)
    return line, total, pairs


def main(argv=None):
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument("--root", help="worktree root (default: the repo above this script)")
    mode = parser.add_mutually_exclusive_group()
    mode.add_argument(
        "--dry-run",
        action="store_true",
        help="print the change list without writing (the default)",
    )
    mode.add_argument(
        "--apply",
        action="store_true",
        help="write the changes",
    )
    args = parser.parse_args(argv)
    root = repository_root(args.root).resolve()
    script = Path(__file__).resolve()
    compiled = patterns()
    changed_files = 0
    changed_lines = 0
    replacements = 0
    per_folder = {}
    outgoing = []
    skipped = []
    failed = []
    for relative in tracked_files(root):
        if not eligible(relative):
            continue
        path = contained_file(root, relative)
        if path is None:
            skipped.append(relative)
            continue
        if path == script:
            continue
        try:
            data = path.read_bytes()
        except (FileNotFoundError, NotADirectoryError, IsADirectoryError):
            # Deleted from the working tree, or a submodule: no text to rewrite.
            continue
        except OSError as error:
            if error.errno == errno.ELOOP:
                # Python 3.13 and newer resolve through a link loop; reading then fails.
                skipped.append(relative)
            else:
                failed.append("could not read %s: %s" % (shown(relative), error.strerror or error))
            continue
        try:
            text = data.decode("utf-8")
        except UnicodeDecodeError:
            continue
        if "\x00" in text:
            continue
        lines = text.splitlines(keepends=True)
        new_lines = []
        file_changes = []
        file_lines = 0
        file_replacements = 0
        # check_config.py's path constants are logical config-relative values: Context.path()
        # applies STACK_DIR, so adding `stack/` to them would double the prefix. Only its
        # root-anchored references are rewritten.
        allow_bare = not relative.endswith("scripts/check_config.py")
        for number, line in enumerate(lines, 1):
            new_line, count, pairs = rewrite_line(line, compiled, allow_bare)
            new_lines.append(new_line)
            if count:
                file_lines += 1
                file_replacements += count
                file_changes.append((relative, number, line, new_line, pairs))
        if not file_lines:
            continue
        new_text = "".join(new_lines)
        if new_text == text:
            continue
        if args.apply:
            # A file that cannot be written is reported, and the run goes on with the rest.
            try:
                path.write_bytes(new_text.encode("utf-8"))
            except OSError as error:
                failed.append("could not write %s: %s" % (shown(relative), error.strerror or error))
                continue
        outgoing.extend(file_changes)
        changed_files += 1
        changed_lines += file_lines
        replacements += file_replacements
        top = relative.split("/", 1)[0] if "/" in relative else "(repo root)"
        per_folder[top] = per_folder.get(top, 0) + file_lines
    mode = "apply" if args.apply else "dry run"
    print("migrate_paths.py: %s at %s" % (mode, shown(str(root))))
    for relative, number, old, new, pairs in outgoing:
        labels = ", ".join("%s -> %s" % pair for pair in pairs)
        print("%s:%d: %s" % (shown(relative), number, labels))
        print("  - %s" % old.rstrip("\n"))
        print("  + %s" % new.rstrip("\n"))
    for relative in skipped:
        print("skipped %s: a symbolic link or a path outside the worktree root" % shown(relative))
    print()
    print(
        "summary: %d file(s), %d line(s), %d replacement(s)"
        % (changed_files, changed_lines, replacements)
    )
    for name in sorted(per_folder):
        print("  %-24s %d line(s)" % (shown(name), per_folder[name]))
    for message in failed:
        print("migrate_paths.py: %s" % message, file=sys.stderr)
    return 1 if failed else 0


if __name__ == "__main__":
    sys.exit(main())
