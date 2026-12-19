"""Write structures/explorer.html: a tree plus a viewer that fetches each file's real content."""

import json
from pathlib import Path

try:
    import tomllib
except ModuleNotFoundError:  # Python 3.9/3.10 read the one key without a TOML library
    tomllib = None

CFG = Path(__file__).resolve().parent.parent
REGISTRY = CFG / "_cross_target" / "folder-structures" / "repo.toml"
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


def target_paths(targets):
    """Every file of the target folders, as config-relative POSIX paths."""
    paths = []
    for target in targets:
        for p in sorted((CFG / target).rglob("*")):
            if p.is_file():
                paths.append(p.relative_to(CFG).as_posix())
    return paths


def explorer_html(paths, targets):
    """The explorer page for these file paths and target ids."""
    manifest = json.dumps(paths, indent=2).replace("<", "\\u003c")
    targets_json = json.dumps(targets).replace("<", "\\u003c")
    return f"""<!doctype html>
<html lang="en"><head><meta charset="utf-8">
<meta name="viewport" content="width=device-width,initial-scale=1">
<title>The reusable stack — config explorer</title>
<style>
  :root {{ --bg:#0f1115; --panel:#161a21; --line:#2a2f3a; --fg:#e6e9ef; --muted:#98a2b3;
           --accent:#7aa2ff; --hit:#57d38c; }}
  @media (prefers-color-scheme: light) {{
    :root {{ --bg:#f7f8fa; --panel:#fff; --line:#e2e6ec; --fg:#1b1f27; --muted:#5b6472;
             --accent:#3056c7; --hit:#1a7f4b; }}
  }}
  * {{ box-sizing:border-box; }}
  html,body {{ height:100%; margin:0; }}
  body {{ display:flex; flex-direction:column; background:var(--bg); color:var(--fg);
          font:14px/1.5 -apple-system,BlinkMacSystemFont,"Segoe UI",Inter,Roboto,sans-serif; }}
  header {{ display:flex; align-items:baseline; gap:14px; padding:12px 16px;
            border-bottom:1px solid var(--line); background:var(--panel); }}
  header h1 {{ font-size:15px; margin:0; }}
  header .meta {{ color:var(--muted); font-size:12px; }}
  header input {{ margin-left:auto; width:260px; padding:6px 9px; border-radius:8px;
                  border:1px solid var(--line); background:var(--bg); color:var(--fg); }}
  main {{ flex:1; display:flex; min-height:0; }}
  #tree {{ width:390px; overflow:auto; border-right:1px solid var(--line); padding:8px 6px 40px; }}
  #view {{ flex:1; display:flex; flex-direction:column; min-width:0; }}
  #path {{ padding:8px 14px; border-bottom:1px solid var(--line); color:var(--muted);
           font-family:ui-monospace,SFMono-Regular,Menlo,monospace; font-size:12px;
           white-space:nowrap; overflow:hidden; text-overflow:ellipsis; background:var(--panel); }}
  #content {{ flex:1; overflow:auto; margin:0; padding:14px 16px 60px;
              font:12.5px/1.55 ui-monospace,SFMono-Regular,Menlo,monospace; white-space:pre; }}
  ul {{ list-style:none; margin:0; padding-left:14px; }}
  li.dir {{ margin:1px 0; }}
  li.dir > span {{ cursor:pointer; color:var(--accent); font-weight:600; }}
  li.file {{ cursor:pointer; padding:1px 6px; border-radius:6px; color:var(--fg);
             font-family:ui-monospace,SFMono-Regular,Menlo,monospace; font-size:12.5px; }}
  li.file:hover {{ background:var(--line); }}
  li.file.active {{ background:var(--accent); color:#fff; }}
  li.dir:focus-visible, li.file:focus-visible {{
    outline:2px solid var(--accent); outline-offset:1px; }}
  .count {{ color:var(--muted); font-weight:400; font-size:11px; margin-left:6px; }}
  .hint {{ color:var(--muted); padding:40px; text-align:center; }}
  .hit {{ color:var(--hit); }}
</style></head>
<body>
<header>
  <h1>The reusable stack — config explorer</h1>
  <span class="meta" id="meta"></span>
  <input id="q" placeholder="filter files…" autocomplete="off">
</header>
<main>
  <div id="tree" role="tree" aria-label="config files"></div>
  <div id="view">
    <div id="path">pick a file</div>
    <pre id="content" class="hint">The real content of every file loads here. Click a file in the tree; the page fetches it from the config folder served over HTTP.</pre>
  </div>
</main>
<script>
const FILES = {manifest};
const TARGETS = {targets_json};
document.getElementById('meta').textContent = FILES.length + ' files · ' + TARGETS.length + ' targets';

function buildTree(list) {{
  const root = Object.create(null);
  for (const p of list) {{
    const parts = p.split('/');
    let node = root;
    for (let i = 0; i < parts.length; i++) {{
      const k = parts[i];
      if (i === parts.length - 1) node[k] = node[k] || null;
      else {{ node[k] = node[k] || Object.create(null); node = node[k]; }}
    }}
  }}
  return root;
}}

function count(node) {{
  if (node === null) return 1;
  return Object.values(node).reduce((s, v) => s + count(v), 0);
}}

// Enter and Space activate a focused tree item, as a button does. The target check
// keeps a key press on a nested item from activating its parent folder too.
function keyActivate(el, action) {{
  el.addEventListener('keydown', (event) => {{
    if (event.target === el && (event.key === 'Enter' || event.key === ' ')) {{
      event.preventDefault();
      action();
    }}
  }});
}}

function setExpanded(item, expanded) {{
  const group = item.querySelector('ul');
  if (!group) return;
  group.style.display = expanded ? '' : 'none';
  item.setAttribute('aria-expanded', String(expanded));
}}

function isVisible(el) {{
  for (let n = el.parentElement; n; n = n.parentElement) {{
    if (n.style && n.style.display === 'none') return false;
    if (n.id === 'tree') break;
  }}
  return true;
}}

function visibleItems() {{
  return [...document.querySelectorAll('[role="treeitem"]')].filter(isVisible);
}}

// WAI-ARIA roving tabindex: exactly one treeitem is in the page's Tab order. The active
// item (the first visible one after a build) carries tabindex="0"; every other treeitem
// carries -1, and focus movement or a tree rebuild moves the 0 with the active item.
let activeItem = null;
function setActiveItem(item) {{
  if (!item || item === activeItem) return;
  if (activeItem) activeItem.tabIndex = -1;
  activeItem = item;
  activeItem.tabIndex = 0;
}}
function resetActiveItem() {{
  const items = visibleItems();
  activeItem = null;
  for (const item of items) item.tabIndex = -1;
  if (items[0]) setActiveItem(items[0]);
}}

// Arrow keys move through the visible tree items; Right expands or steps into a
// folder, Left collapses or steps back to the parent folder.
function treeKeydown(event) {{
  const item = event.target.closest ? event.target.closest('[role="treeitem"]') : null;
  if (!item) return;
  const items = visibleItems();
  const at = items.indexOf(item);
  if (event.key === 'ArrowDown') {{
    event.preventDefault();
    if (items[at + 1]) items[at + 1].focus();
  }} else if (event.key === 'ArrowUp') {{
    event.preventDefault();
    if (items[at - 1]) items[at - 1].focus();
  }} else if (event.key === 'ArrowRight') {{
    event.preventDefault();
    const group = item.querySelector('ul');
    if (!group) return;
    if (item.getAttribute('aria-expanded') !== 'true') setExpanded(item, true);
    else {{
      const first = group.querySelector('[role="treeitem"]');
      if (first) first.focus();
    }}
  }} else if (event.key === 'ArrowLeft') {{
    event.preventDefault();
    const group = item.querySelector('ul');
    if (group && item.getAttribute('aria-expanded') === 'true') setExpanded(item, false);
    else if (item.parentElement && item.parentElement.closest) {{
      const parent = item.parentElement.closest('[role="treeitem"]');
      if (parent) parent.focus();
    }}
  }}
}}

function render(node, base, open) {{
  const ul = document.createElement('ul');
  ul.setAttribute('role', 'group');
  const dirs = Object.entries(node).filter(([, v]) => v !== null).sort((a, b) => a[0].localeCompare(b[0]));
  const files = Object.entries(node).filter(([, v]) => v === null).map(([k]) => k).sort();
  for (const [name, sub] of dirs) {{
    const li = document.createElement('li');
    li.className = 'dir';
    li.tabIndex = -1;
    li.setAttribute('role', 'treeitem');
    const span = document.createElement('span');
    span.textContent = name + '/ ';
    const badge = document.createElement('span');
    badge.className = 'count';
    badge.textContent = String(count(sub));
    span.appendChild(badge);
    const inner = render(sub, base + name + '/', open - 1);
    inner.style.display = open > 0 ? '' : 'none';
    li.setAttribute('aria-expanded', String(open > 0));
    const toggle = () => {{
      const collapsing = inner.style.display !== 'none';
      inner.style.display = collapsing ? 'none' : '';
      li.setAttribute('aria-expanded', String(!collapsing));
    }};
    span.onclick = () => {{ setActiveItem(li); toggle(); }};
    keyActivate(li, toggle);
    li.appendChild(span); li.appendChild(inner); ul.appendChild(li);
  }}
  for (const name of files) {{
    const li = document.createElement('li');
    li.className = 'file';
    li.textContent = name;
    li.tabIndex = -1;
    li.setAttribute('role', 'treeitem');
    li.onclick = () => {{ setActiveItem(li); load(base + name, li); }};
    keyActivate(li, () => load(base + name, li));
    ul.appendChild(li);
  }}
  return ul;
}}

// Each click starts a new request and aborts the previous one; only the newest
// request may write the viewer, so a slow older response never replaces it.
let loadRequest = 0;
let loadAbort = null;

async function load(path, el) {{
  const request = ++loadRequest;
  if (loadAbort) loadAbort.abort();
  const controller = new AbortController();
  loadAbort = controller;
  document.querySelectorAll('li.file.active').forEach(n => n.classList.remove('active'));
  el.classList.add('active');
  document.getElementById('path').textContent = path;
  const pre = document.getElementById('content');
  pre.className = '';
  pre.textContent = 'loading…';
  try {{
    const r = await fetch('../../' + path.split('/').map(encodeURIComponent).join('/'), {{ signal: controller.signal }});
    if (!r.ok) throw new Error('HTTP ' + r.status);
    const text = await r.text();
    if (request === loadRequest) pre.textContent = text;
  }} catch (e) {{
    if (request === loadRequest) {{
      pre.textContent = 'could not load ' + path + '\\n' + e + '\\n\\nServe the config folder over HTTP (stack/scripts/serve_config.py) — file:// blocks fetch.';
    }}
  }}
}}

const tree = document.getElementById('tree');
tree.addEventListener('keydown', treeKeydown);
// Focus landing on a treeitem (arrow keys, click, or script) makes it the roving tab stop.
tree.addEventListener('focusin', (event) => {{
  const item = event.target.closest ? event.target.closest('[role="treeitem"]') : null;
  if (item) setActiveItem(item);
}});
tree.appendChild(render(buildTree(FILES), '', 2));
resetActiveItem();
if (location.hash) {{
  let want = '';
  try {{
    want = decodeURIComponent(location.hash.slice(1));
  }} catch {{}}
  if (want) {{
    const p = FILES.find(f => f === want) || FILES.find(f => f.endsWith('/' + want));
    if (p) load(p, document.createElement('li'));
  }}
}}
const q = document.getElementById('q');
q.oninput = () => {{
  const t = q.value.trim().toLowerCase();
  const list = t ? FILES.filter(p => p.toLowerCase().includes(t)) : FILES;
  tree.innerHTML = '';
  tree.appendChild(render(buildTree(list), '', t ? 4 : 2));
  resetActiveItem();
}};
</script>
</body></html>"""


def main(out=CFG / "_blueprints" / "structures" / "explorer.html"):
    targets = active_targets()
    paths = target_paths(targets)
    data = explorer_html(paths, targets).encode("utf-8")
    out.write_bytes(data)
    print("wrote", out, len(data), "bytes,", len(paths), "paths")


if __name__ == "__main__":
    main()
