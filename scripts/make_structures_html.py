"""Render the structure maps as one self-contained HTML page.

The page is stack documentation: it never reads ``config/project.toml`` and never writes the
host app's display name (or a product word) into a page under ``stack/``. The title is the
generic stack title; the worked example's own name is the only product name a structure page
may show, and it comes from the sample tree, not from this repo's config.
"""

import html as html_lib
import re

from pathlib import Path

try:
    import tomllib
except ModuleNotFoundError:  # Python 3.9/3.10: fall back to the checked-in target list
    tomllib = None

CFG = Path(__file__).resolve().parent.parent
REGISTRY = CFG / "_cross_target" / "folder-structures" / "repo.toml"
# The registry's active rows, in registry order. The fallback keeps the script usable on an
# interpreter without tomllib; it is the same list the registry carries today.
FALLBACK_TARGETS = [
    "_cross_target", "rust-backend", "rust-sdk", "kotlin-sdk", "kotlin-app", "c-lib",
    "python-worker", "react-web", "graphics", "swift-sdk", "swift-app",
    "browser-extension", "desktop", "macos-app", "watchos-app", "wear-app",
    "rust-runtime", "typescript-sdk", "wasm-runtime",
    "cpp-backend", "cpp-sdk", "cpp-runtime",
    "c-backend", "c-sdk", "c-runtime",
    "goose-backend", "goose-sdk", "goose-runtime",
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


PARTS = ["folder-structures", "design-rules", "code-structures", "comment-structures",
         "compliance-test-prompts-for-llm-agent"]


def build(base):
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


def count(node):
    if node is None:
        return 1
    return sum(count(v) for v in node.values())


def render(node, depth=0):
    items = sorted(node.items(), key=lambda kv: (kv[0] is None, str(kv[0])))
    dirs = [(k, v) for k, v in items if v is not None]
    files = [k for k, v in items if v is None]
    out = []
    for name, sub in dirs:
        inner = render(sub, depth + 1)
        label = f'<span class="dir">{html_lib.escape(name)}/</span> <span class="badge">{count(sub)}</span>'
        if depth < 2:
            out.append(f'<li><details open><summary>{label}</summary><ul>{inner}</ul></details></li>')
        else:
            out.append(f'<li><details><summary>{label}</summary><ul>{inner}</ul></details></li>')
    if files:
        out.append(
            '<li class="files">'
            + ', '.join(f'<span class="file">{html_lib.escape(f)}</span>' for f in files)
            + '</li>'
        )
    return "".join(out)


def structures_html(targets):
    """The structure-map page for these target ids, read from the tree on disk."""
    rows, sections = [], []
    for target in targets:
        base = CFG / target
        tree = build(base)
        total = sum(1 for p in base.rglob("*") if p.is_file())
        counts = {p: (sum(1 for _ in (base / p).rglob("*") if _.is_file()) if (base / p).exists() else 0) for p in PARTS}
        rows.append((target, total, counts))
        target_esc = html_lib.escape(target, quote=True)
        sections.append(f"""
    <section id="{target_esc}">
      <h2>{target_esc} <span class="badge big">{total}</span></h2>
      <div class="cards">
        {''.join(f'<div class="card"><div class="n">{counts[p]}</div><div class="l">{html_lib.escape(p)}</div></div>' for p in PARTS)}
      </div>
      <ul class="tree">{render(tree)}</ul>
    </section>""")

    grand = sum(r[1] for r in rows)
    sample_md = (CFG / "_blueprints" / "structures" / "sample-project.md").read_text(encoding="utf-8")
    m = re.search(r"```text\n(.*?)```", sample_md, re.S)
    sample_tree = m.group(1).rstrip() if m else "(sample tree missing)"
    table = "".join(
        f"<tr><td><a href='#{html_lib.escape(t, quote=True)}'>{html_lib.escape(t)}</a></td><td class='num'>{tot}</td>"
        + "".join(f"<td class='num'>{c[p]}</td>" for p in PARTS) + "</tr>"
        for t, tot, c in rows)

    return f"""<!doctype html>
<html lang="en"><head><meta charset="utf-8">
<meta name="viewport" content="width=device-width,initial-scale=1">
<title>Stack config structure maps</title>
<style>
  :root {{ --bg:#0f1115; --panel:#171a21; --line:#2a2f3a; --fg:#e6e9ef; --muted:#9aa4b2;
           --accent:#7aa2ff; --green:#57d38c; --amber:#f2b55c; }}
  @media (prefers-color-scheme: light) {{
    :root {{ --bg:#f7f8fa; --panel:#fff; --line:#e3e6ec; --fg:#1b1f27; --muted:#5b6472;
             --accent:#3056c7; --green:#1a7f4b; --amber:#9a6212; }}
  }}
  * {{ box-sizing:border-box; }}
  body {{ margin:0; background:var(--bg); color:var(--fg);
          font:15px/1.55 -apple-system,BlinkMacSystemFont,"Segoe UI",Inter,Roboto,sans-serif; }}
  header {{ padding:42px 40px 18px; border-bottom:1px solid var(--line); }}
  h1 {{ margin:0 0 6px; font-size:30px; letter-spacing:-.02em; }}
  .sub {{ color:var(--muted); }}
  main {{ padding:28px 40px 80px; max-width:1180px; margin:0 auto; }}
  h2 {{ font-size:21px; margin:46px 0 12px; padding-bottom:8px; border-bottom:1px solid var(--line); }}
  .badge {{ display:inline-block; min-width:2.2em; padding:1px 7px; border-radius:999px;
            background:var(--line); color:var(--muted); font-size:12px; text-align:center; }}
  .badge.big {{ font-size:13px; }}
  table {{ width:100%; border-collapse:collapse; background:var(--panel);
           border:1px solid var(--line); border-radius:12px; overflow:hidden; margin:14px 0 8px; }}
  th,td {{ padding:10px 12px; border-bottom:1px solid var(--line); text-align:left; }}
  th {{ font-size:12px; text-transform:uppercase; letter-spacing:.06em; color:var(--muted); }}
  tr:last-child td {{ border-bottom:none; }}
  td.num {{ text-align:right; font-variant-numeric:tabular-nums; }}
  a {{ color:var(--accent); text-decoration:none; }}
  .cards {{ display:flex; gap:10px; flex-wrap:wrap; margin:8px 0 14px; }}
  .card {{ background:var(--panel); border:1px solid var(--line); border-radius:10px;
           padding:10px 14px; min-width:150px; }}
  .card .n {{ font-size:20px; font-weight:600; }}
  .card .l {{ font-size:12px; color:var(--muted); }}
  ul.tree {{ list-style:none; padding-left:16px; margin:6px 0; border-left:1px solid var(--line); }}
  ul.tree ul {{ border-left:1px dashed var(--line); }}
  li {{ margin:2px 0; }}
  summary {{ cursor:pointer; padding:1px 0; }}
  summary::marker {{ color:var(--muted); }}
  .dir {{ font-family:ui-monospace,SFMono-Regular,Menlo,monospace; }}
  .files {{ font-family:ui-monospace,SFMono-Regular,Menlo,monospace; font-size:13px;
            color:var(--muted); padding:2px 0 2px 8px; }}
  .file {{ white-space:nowrap; }}
  .grid {{ display:grid; grid-template-columns:repeat(auto-fit,minmax(210px,1fr)); gap:10px; }}
  .kpi {{ background:var(--panel); border:1px solid var(--line); border-radius:12px; padding:16px 18px; }}
  .kpi .v {{ font-size:26px; font-weight:650; }}
  .kpi .k {{ color:var(--muted); font-size:12px; text-transform:uppercase; letter-spacing:.06em; }}
  pre {{ background:var(--panel); border:1px solid var(--line); border-radius:12px; padding:16px;
         overflow:auto; font-size:12.5px; line-height:1.5; }}
  footer {{ color:var(--muted); font-size:12px; margin-top:50px; }}
</style></head>
<body>
<header>
  <h1>The reusable stack — config structure maps</h1>
  <div class="sub">{len(rows)} active target folders · {grand} files · the 19 check_config.py checks</div>
</header>
<main>
  <div class="grid">
    <div class="kpi"><div class="v">{len(rows)}</div><div class="k">targets</div></div>
    <div class="kpi"><div class="v">{grand}</div><div class="k">files</div></div>
    <div class="kpi"><div class="v">{sum(c['design-rules'] for _,_,c in rows)}</div><div class="k">design rules</div></div>
    <div class="kpi"><div class="v">{sum(c['code-structures'] for _,_,c in rows)}</div><div class="k">code templates</div></div>
    <div class="kpi"><div class="v">{sum(c['comment-structures'] for _,_,c in rows)}</div><div class="k">comment templates</div></div>
  </div>

  <h2>Sample generated project</h2>
  <p class="sub">What the config produces once scaffolded — module names from the phase-1 sets, file
  names from the element rules. A sample module is shown in full; siblings repeat the shape.</p>
  <pre>{html_lib.escape(sample_tree)}</pre>

  <h2>Totals</h2>
  <table>
    <thead><tr><th>Target</th><th class="num">Total</th>
      {''.join(f'<th class="num">{html_lib.escape(p.replace("-structures","").replace("-test-prompts-for-llm-agent",""))}</th>' for p in PARTS)}
    </tr></thead>
    <tbody>{table}
      <tr><td><strong>all</strong></td><td class="num"><strong>{grand}</strong></td>
      {''.join(f'<td class="num"><strong>{sum(c[p] for _,_,c in rows)}</strong></td>' for p in PARTS)}</tr>
    </tbody>
  </table>
  <p class="sub">Every target carries the same five parts: where code goes (folder-structures), how it must be
  written (design-rules), code and comment templates, and a compliance prompt. Collapse any tree below.</p>

{''.join(sections)}

  <footer>Generated from the tree on disk by <code>stack/scripts/make_structures_html.py</code>; regenerate after any
  config change. Documentation only — not a generation input.</footer>
</main>
</body></html>"""


def main(out=CFG / "_blueprints" / "structures" / "index.html"):
    data = structures_html(active_targets()).encode("utf-8")
    out.write_bytes(data)
    print("wrote", out, len(data), "bytes")


if __name__ == "__main__":
    main()
