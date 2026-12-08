"""Generate structure maps: a full file tree per active config target, plus an index."""

import re
from pathlib import Path

try:
    import tomllib
except ModuleNotFoundError:  # Python 3.9/3.10: fall back to the checked-in target list
    tomllib = None

CFG = Path(__file__).resolve().parent.parent
OUT = CFG / "_blueprints" / "structures"
REGISTRY = CFG / "_cross_target" / "folder-structures" / "repo.toml"
# The registry's active rows, in registry order. The fallback is the same list the registry
# carries today and keeps the script usable on an interpreter without tomllib.
FALLBACK_TARGETS = [
    "_cross_target", "rust-backend", "rust-sdk", "kotlin-sdk", "kotlin-app", "c-lib",
    "python-worker", "react-web", "graphics", "swift-sdk", "swift-app",
    "browser-extension", "desktop", "macos-app", "watchos-app", "wear-app",
]


def active_targets():
    """The registry's active target ids, or the checked-in list when the registry is unreadable."""
    if tomllib is None:
        return FALLBACK_TARGETS
    try:
        data = tomllib.loads(REGISTRY.read_text(encoding="utf-8"))
    except (OSError, tomllib.TOMLDecodeError):
        return FALLBACK_TARGETS
    rows = data.get("targets")
    if not isinstance(rows, dict):
        return FALLBACK_TARGETS
    found = [
        target
        for target, row in rows.items()
        if isinstance(row, dict) and row.get("status") == "active"
    ]
    return found or FALLBACK_TARGETS


TARGETS = active_targets()


def build(base: Path):
    tree = {}
    for p in sorted(base.rglob("*")):
        if not p.is_file():
            continue
        parts = p.relative_to(base).parts
        node = tree
        for part in parts[:-1]:
            node = node.setdefault(part, {})
        node[parts[-1]] = None
    return tree


def count(node) -> int:
    if node is None:
        return 1
    return sum(count(v) for v in node.values())


def render(node, prefix="", name="", depth=0):
    lines = []
    if name:
        lines.append(f"{prefix}{name}/ ({count(node)} files)")
    items = sorted(node.items(), key=lambda kv: (kv[0] is None, str(kv[0])))
    dirs = [(k, v) for k, v in items if v is not None]
    files = [k for k, v in items if v is None]
    ordered = dirs + [(f, None) for f in files]
    for i, (k, v) in enumerate(ordered):
        last = i == len(ordered) - 1
        branch = "└── " if last else "├── "
        if v is None:
            lines.append(f"{prefix}{branch}{k}")
        else:
            sub_prefix = prefix + ("    " if last else "│   ")
            lines.append(f"{prefix}{branch}{k}/ ({count(v)} files)")
            lines.extend(render(v, sub_prefix, "", depth + 1))
    return lines


def folder_counts(base: Path):
    names = ["folder-structures", "design-rules", "code-structures", "comment-structures",
             "compliance-test-prompts-for-llm-agent"]
    data = {}
    for n in names:
        d = base / n
        data[n] = sum(1 for _ in d.rglob("*") if _.is_file()) if d.exists() else 0
    data["total"] = sum(1 for _ in base.rglob("*") if _.is_file())
    return data


def repo_tree() -> str:
    text = (CFG / "_blueprints" / "_cross_target.md").read_text(encoding="utf-8")
    start = text.index("## 2. Project layout")
    end = text.index("## 3.", start)
    body = text[start:end]
    m = re.search(r"```(?:text)?\n(.*?)```", body, re.S)
    return m.group(1).rstrip() if m else "(tree not found)"


OUT.mkdir(parents=True, exist_ok=True)

rows = []
for target in TARGETS:
    base = CFG / target
    counts = folder_counts(base)
    rows.append((target, counts))
    tree = build(base)
    lines = [
        f"# `{target}/` — file structure",
        "",
        f"Generated from the tree on disk. **{counts['total']} files**: "
        f"folder-structures {counts['folder-structures']}, design-rules {counts['design-rules']}, "
        f"code-structures {counts['code-structures']}, comment-structures {counts['comment-structures']}, "
        f"compliance {counts['compliance-test-prompts-for-llm-agent']}.",
        "",
        "```text",
        f"{target}/ ({counts['total']} files)",
    ]
    lines.extend(render(tree, "", "", 0))
    lines += ["```", ""]
    (OUT / f"{target}.md").write_text("\n".join(lines), encoding="utf-8")

index = [
    "# Structure maps",
    "",
    "Generated documentation: one file tree and one count table per active config target, plus the",
    "planned repository layout, the sample generated project and the Python worker's layout. The",
    "generator reads the current tree on disk and the active rows of",
    "`stack/_cross_target/folder-structures/repo.toml [targets]`; it does not read `config/project.toml`",
    "and writes no app display name. These pages are documentation, not generation inputs.",
    "",
    "`stack/scripts/make_structures.py` writes `README.md` and the per-target `*.md` pages;",
    "`stack/scripts/make_structures_html.py` writes `index.html` from the same tree.",
    "",
    "Regenerate both after any config change, from `.code-generation-config/`:",
    "",
    "```sh",
    "python3 stack/scripts/make_structures.py",
    "python3 stack/scripts/make_structures_html.py",
    "```",
    "",
    "| Target | Total | folder-structures | design-rules | code-structures | comment-structures | compliance |",
    "|---|---:|---:|---:|---:|---:|---:|",
]
for target, c in rows:
    index.append(
        f"| [`{target}`]({target}.md) | {c['total']} | {c['folder-structures']} | {c['design-rules']} | "
        f"{c['code-structures']} | {c['comment-structures']} | {c['compliance-test-prompts-for-llm-agent']} |"
    )
total = sum(c["total"] for _, c in rows)
sample_md = (OUT / "sample-project.md").read_text(encoding="utf-8")
_m = re.search(r"```text\n(.*?)```", sample_md, re.S)
sample_tree = _m.group(1).rstrip() if _m else "(sample tree missing)"
index += ["", f"**{total} files across the {len(rows)} generated target folders.**", "",
          "## Planned repository layout", "",
          "From `stack/_blueprints/_cross_target.md` §2.1 — what the config generates into:", "",
          "```text", repo_tree(), "```", "",
          "## Sample generated project", "",
          "Module names from the phase-1 sets; file names from the element rules.", "",
          "```text", sample_tree, "```", "",
          "## The Python worker's layout", "",
          "From `stack/_blueprints/python-worker.md` §2:", "", "```text",
          "workers/{worker}/",
          "├── pyproject.toml      # project metadata, deps, ruff, mypy (strict), pytest",
          "├── ruff.toml           # the lint/format rule set",
          "├── README.md",
          "├── src/{worker}/",
          "│   ├── __init__.py",
          "│   ├── main.py         # app factory + uvicorn entry (api layer)",
          "│   ├── api/            # FastAPI routers, pydantic schemas, dependencies",
          "│   ├── application/    # session orchestration, ports, errors",
          "│   └── infrastructure/ # telephony, speech, http, config, signing",
          "└── tests/              # pytest suites, conftest, fakes",
          "```", ""]
(OUT / "README.md").write_text("\n".join(index), encoding="utf-8")
print("wrote", len(rows) + 1, "files to", OUT)
print("totals:", [(t, c["total"]) for t, c in rows], "sum:", total)
