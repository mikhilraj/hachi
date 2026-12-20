"""Regression tests for the structure-map generators and the path migration."""

import io
import json
import os
import re
import shutil
import subprocess
import sys
import tempfile
import tomllib
import unittest
from unittest import mock
from contextlib import redirect_stderr, redirect_stdout
from importlib.util import find_spec
from pathlib import Path

scripts_dir = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(scripts_dir.parent))
# A regular package named scripts in the caller can shadow this namespace package.
if str(scripts_dir) in (find_spec("scripts").submodule_search_locations or ()):
    from scripts import add_target_verdicts, make_explorer, make_structures_html, migrate_paths, serve_config
else:
    sys.path.insert(0, str(scripts_dir))
    import add_target_verdicts
    import make_explorer
    import make_structures_html
    import migrate_paths
    import serve_config

# Five fetch races, each on a fresh page: an older response, an older late body and an
# older HTTP error after the newer response; an older network failure while the newer
# request is pending, then the newest request's own error; and the abort of each
# superseded request.
EXPLORER_RACE = r"""
const vm = require('node:vm');
const script = require('node:fs').readFileSync(process.argv[2], 'utf8');
function page() {
  const elements = {};
  const stub = id => ({ id, textContent: '', className: '', style: {}, children: [],
                        listeners: {},
                        appendChild(child) { this.children.push(child); },
                        setAttribute(name, value) { this[name] = String(value); },
                        addEventListener(type, handler) { this.listeners[type] = handler; },
                        classList: { add() {}, remove() {} } });
  const requests = [];
  const context = vm.createContext({
    AbortController, setTimeout, location: { hash: '' },
    document: { getElementById: id => (elements[id] ||= stub(id)), createElement: () => stub(''),
                querySelectorAll: () => [] },
    fetch: (url, options) => new Promise((resolve, reject) => requests.push({ url, options, resolve, reject })),
  });
  vm.runInContext(script, context);
  return { requests, load: path => context.load(path, stub('')),
           view: () => [elements.path.textContent, elements.content.textContent] };
}
const tick = () => new Promise(done => setTimeout(done, 0));
const ok = text => ({ ok: true, status: 200, text: async () => text });
const failed = status => ({ ok: false, status, text: async () => '' });
(async () => {
  const races = {};
  let p = page();
  p.load('docs/b.txt'); p.load('docs/c.md');
  p.requests[1].resolve(ok('text of c.md')); await tick();
  p.requests[0].resolve(ok('text of b.txt')); await tick();
  races.older_response = p.view();
  p = page();
  let finishBody;
  p.load('docs/b.txt'); p.load('docs/c.md');
  p.requests[0].resolve({ ok: true, status: 200, text: () => new Promise(done => { finishBody = done; }) });
  await tick();
  p.requests[1].resolve(ok('text of c.md')); await tick();
  finishBody('late text of b.txt'); await tick();
  races.older_late_body = p.view();
  p = page();
  p.load('docs/b.txt'); p.load('docs/c.md');
  p.requests[1].resolve(ok('text of c.md')); await tick();
  p.requests[0].resolve(failed(500)); await tick();
  races.older_http_error = p.view();
  p = page();
  p.load('docs/d.md'); p.load('docs/e.md');
  p.requests[0].reject(new Error('late failure')); await tick();
  const pending = p.view();
  p.requests[1].resolve(failed(404)); await tick();
  races.older_failure_then_newest_error = [pending, p.view()[1].split('\n').slice(0, 2)];
  p = page();
  p.load('docs/b.txt'); p.load('docs/c.md'); p.load('docs/d.md');
  races.superseded_requests_abort = p.requests.map(r => Boolean(r.options && r.options.signal && r.options.signal.aborted));
  console.log(JSON.stringify(races));
})();
"""
RACE_RESULTS = {
    "older_response": ["docs/c.md", "text of c.md"],
    "older_late_body": ["docs/c.md", "text of c.md"],
    "older_http_error": ["docs/c.md", "text of c.md"],
    "older_failure_then_newest_error": [["docs/e.md", "loading…"], ["could not load docs/e.md", "Error: HTTP 404"]],
    "superseded_requests_abort": [True, True, False],
}


class ExplorerTests(unittest.TestCase):
    def assert_newest_request_wins(self, page):
        script = page.split("<script>", 1)[1].split("</script>", 1)[0]
        self.assertIn("new AbortController()", script)
        self.assertIn("{ signal: controller.signal }", script)
        self.assertEqual(script.count("if (request === loadRequest)"), 2)
        node = shutil.which("node")
        if node is None:
            self.skipTest("node is not installed; the structural checks above still ran")
        with tempfile.TemporaryDirectory() as tmp:
            (Path(tmp) / "page.js").write_text(script, encoding="utf-8")
            (Path(tmp) / "race.js").write_text(EXPLORER_RACE, encoding="utf-8")
            result = subprocess.run([node, "race.js", "page.js"], cwd=tmp, capture_output=True,
                                    encoding="utf-8")
        self.assertEqual(result.returncode, 0, result.stderr)
        races = json.loads(result.stdout)
        for race, expected in RACE_RESULTS.items():
            with self.subTest(race=race):
                self.assertEqual(races[race], expected)

    def test_tree_keys_include_object_property_names(self):
        page = make_explorer.explorer_html([], [])
        script = page[page.index("function buildTree"):page.index("function keyActivate")]
        check = 'if (count(buildTree(["sdk/constructor", "__proto__/toString"])) !== 2) process.exit(1)'
        subprocess.run(["node", "-e", script + check], check=True)

    def test_only_the_newest_request_writes_the_viewer(self):
        self.assert_newest_request_wins(
            make_explorer.explorer_html(["docs/b.txt", "docs/c.md", "docs/d.md", "docs/e.md"], ["docs"]))

    def test_committed_explorer_keeps_the_newest_request(self):
        # README links the committed page, so it must carry the generator's guard too.
        committed = scripts_dir.parent / "_blueprints" / "structures" / "explorer.html"
        self.assert_newest_request_wins(committed.read_text(encoding="utf-8"))

    def test_tree_items_are_focusable_and_keyboard_activatable(self):
        page = make_explorer.explorer_html(["docs/a.txt"], ["docs"])
        script = page.split("<script>", 1)[1].split("</script>", 1)[0]
        self.assertIn("event.key === 'Enter' || event.key === ' '", script)
        self.assertIn("'treeitem'", script)
        self.assertIn("tabIndex = 0", script)
        self.assertIn('role="tree"', page)

    def test_tree_supports_arrow_keys_and_owns_its_groups(self):
        page = make_explorer.explorer_html(["docs/a.txt"], ["docs"])
        script = page.split("<script>", 1)[1].split("</script>", 1)[0]
        for key in ("ArrowUp", "ArrowDown", "ArrowLeft", "ArrowRight"):
            self.assertIn(key, script)
        self.assertIn("tree.addEventListener('keydown', treeKeydown)", script)
        # The folder item itself is the treeitem, so its child group nests inside it.
        self.assertIn("li.setAttribute('role', 'treeitem')", script)
        self.assertNotIn("span.setAttribute('role', 'treeitem')", script)
        self.assertIn("li.appendChild(inner)", script)
        self.assertIn("li.setAttribute('aria-expanded'", script)


class ServeConfigTests(unittest.TestCase):
    def test_directory_index_html_does_not_mask_out_of_root_index_htm(self):
        # SimpleHTTPRequestHandler serves the first regular index file. A directory
        # named index.html must not satisfy containment while an out-of-root
        # symlinked index.htm is the file the superclass would serve.
        import http.client
        import socket
        from unittest.mock import patch
        with tempfile.TemporaryDirectory() as tmp:
            base = Path(tmp)
            root = base / "root"
            outside = base / "outside"
            sub = root / "sub"
            (sub / "index.html").mkdir(parents=True)
            outside.mkdir()
            secret = outside / "secret.htm"
            secret.write_text("outside secret\n", encoding="utf-8")
            (sub / "index.htm").symlink_to(secret)
            # Exercise the HTTP handler without opening a listening port.
            client, request = socket.socketpair()
            with client, request, patch.object(serve_config, "ROOT", root.resolve()):
                client.settimeout(5)
                request.settimeout(5)
                client.sendall(b"GET /sub/ HTTP/1.0\r\n\r\n")
                serve_config.Handler(request, ("127.0.0.1", 0), None, directory=str(root))
                request.shutdown(socket.SHUT_WR)
                with http.client.HTTPResponse(client) as response:
                    response.begin()
                    self.assertIn(response.status, (403, 404))
                    self.assertNotIn(b"outside secret", response.read())


class GeneratorSizeTests(unittest.TestCase):
    def test_generators_report_the_utf8_size_they_wrote(self):
        for module, name in ((make_explorer, "explorer.html"), (make_structures_html, "index.html")):
            with self.subTest(generator=module.__name__), tempfile.TemporaryDirectory() as tmp:
                out = Path(tmp) / name
                printed = io.StringIO()
                with redirect_stdout(printed):
                    module.main(out=out)
                size = out.stat().st_size
                # The pages hold multi-byte characters, so a character count would differ.
                self.assertLess(len(out.read_text(encoding="utf-8")), size)
                self.assertTrue(printed.getvalue().startswith(f"wrote {out} {size} bytes"), printed.getvalue())


class BlueprintTests(unittest.TestCase):
    def test_documented_roots_and_builds_match_the_registry(self):
        stack = scripts_dir.parent
        repo = stack / "_cross_target/folder-structures/repo.toml"
        registry = tomllib.loads(repo.read_text(encoding="utf-8"))
        for name in ("_cross_target.md", "structures/README.md"):
            text = (stack / "_blueprints" / name).read_text(encoding="utf-8")
            diagram = text.split("<repo root>/", 1)[1].split("```", 1)[0]
            roots = re.findall(r"^[├└]── (\S+)", diagram, re.MULTILINE)
            self.assertCountEqual(roots, registry["tree"]["root_entries"], name)

        builds = {build for row in registry["targets"].values() if row["status"] == "active"
                  for build in row["builds"]}
        recipes = registry["justfile_recipes"]
        order = recipes["common"]["test"].split("in the order ", 1)[1].split(", and fails", 1)[0]
        self.assertCountEqual(order.split(", "), builds)
        self.assertTrue(builds <= recipes["fan_out"].keys())
        self.assertTrue(builds <= registry["ci"]["jobs"].keys())

    def test_registry_descriptions_include_app_and_tooling_folders(self):
        text = (scripts_dir.parent / "_blueprints/GENERATION.md").read_text(encoding="utf-8")
        for prefix in ("- **Which folders are targets.", "| 9 | "):
            line = next(line for line in text.splitlines() if line.startswith(prefix))
            for folder in ("product/", "cli/", "skills/"):
                self.assertIn(folder, line)

    def test_android_layout_matches_the_sdk_project_inventory(self):
        blueprints = scripts_dir.parent / "_blueprints"
        layouts = {}
        for name in ("kotlin-app.md", "_cross_target.md", "structures/README.md"):
            text = (blueprints / name).read_text(encoding="utf-8")
            sdk = next(line for line in text.splitlines() if "sdk/" in line and "kotlin-sdk" in line
                       and "Gradle projects" in line)
            self.assertIn("31 Gradle projects", sdk)
            layouts[name] = sdk
        self.assertEqual(layouts["structures/README.md"], layouts["_cross_target.md"])
        self.assertIn("shared/{ffi,keystore}/infrastructure/", layouts["_cross_target.md"])
        self.assertIn("shared/{core,observability}/{domain,application,infrastructure}/",
                      layouts["_cross_target.md"])


class VerdictMigrationTests(unittest.TestCase):
    def test_preflight_and_apply_use_the_same_binds_edits(self):
        tool = add_target_verdicts
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            files = [root / f"rule{i:02}.toml" for i in range(20)]
            verdicts = {target: [(file.name, None, "bind", "L-01") for file in files] for target in tool.IDS}
            original = '[metadata]\nbinds=["rust-sdk",] # ]\n'
            for file in files:
                file.write_text(original, encoding="utf-8")
            files[-1].write_text("[metadata]\n", encoding="utf-8")
            with mock.patch.multiple(tool, DESIGN_RULES=root, VERDICTS=verdicts,
                                     load_known=lambda: ({"L-01": ""}, {}, {}), load_critical=set), \
                    redirect_stdout(io.StringIO()):
                for args in (["--dry-run"], []):
                    with mock.patch.object(sys, "argv", ["script", *args]), self.assertRaisesRegex(SystemExit, "no binds"):
                        tool.main()
                    self.assertTrue(all(f.read_text(encoding="utf-8") == original for f in files[:-1]))
                files[-1].write_text('[metadata]\nbinds=[ # ]\n "rust-sdk" # ]\n # ]\n]\n', encoding="utf-8")
                with mock.patch.object(sys, "argv", ["script", "--dry-run"]):
                    self.assertEqual(tool.main(), 0)
                self.assertEqual(files[0].read_text(encoding="utf-8"), original)
                with mock.patch.object(sys, "argv", ["script"]):
                    self.assertEqual(tool.main(), 0)
                for file in files:
                    text = file.read_text(encoding="utf-8")
                    self.assertIn("# ]", text)
                    self.assertEqual(tool.tomllib.loads(text)["metadata"]["binds"], ["rust-sdk", *tool.IDS])


class MigratePathsTests(unittest.TestCase):
    OLD_LINE = "see .code-generation-config/rust-sdk/README.md\n"
    NEW_LINE = "see .code-generation-config/stack/rust-sdk/README.md\n"

    def run_migration(self, *args):
        printed = io.StringIO()
        with redirect_stdout(printed):
            self.assertEqual(migrate_paths.main(["--root", str(self.root), *args]), 0)
        return printed.getvalue()

    def test_exact_preservation_and_root_prefixes(self):
        line = "_blueprints/_audit.md _blueprints/_audit.md.bak my.code-generation-config/rust-sdk/a.toml"
        rewritten, count, _ = migrate_paths.rewrite_line(line, migrate_paths.patterns())
        self.assertEqual(count, 1)
        self.assertEqual(rewritten, line.replace(" _blueprints/", " stack/_blueprints/"))

    def test_bare_script_references_require_exact_names(self):
        compiled = migrate_paths.patterns()
        for name in ("scripts/check_config.py", "scripts/clean_targets.txt"):
            with self.subTest(name=name):
                other = f"{name}i {name}.bak {name}-old {name}/child stack/{name} {name}~ {name}+local"
                line = f"`{name}` {name}:17 |{name}| {other}\n"
                rewritten, count, _ = migrate_paths.rewrite_line(line, compiled)
                self.assertEqual(rewritten, f"`stack/{name}` stack/{name}:17 |stack/{name}| {other}\n")
                self.assertEqual(count, 3)

    def test_links_and_paths_outside_the_root_are_never_read_or_written(self):
        with tempfile.TemporaryDirectory() as tmp:
            self.root = Path(tmp) / "repo"
            outside = Path(tmp) / "outside"
            (self.root / "linked").mkdir(parents=True)
            outside.mkdir()
            target = outside / "target.md"
            target.write_text(self.OLD_LINE, encoding="utf-8")
            (outside / "inner.md").write_text(self.OLD_LINE, encoding="utf-8")
            (self.root / "inside.md").write_text(self.OLD_LINE, encoding="utf-8")
            (self.root / "link.md").symlink_to(target)
            (self.root / "linked" / "inner.md").write_text(self.OLD_LINE, encoding="utf-8")
            subprocess.run(["git", "init", "-q"], cwd=self.root, check=True)
            subprocess.run(["git", "add", "."], cwd=self.root, check=True)
            # The index still lists linked/inner.md after its folder becomes a link.
            shutil.rmtree(self.root / "linked")
            (self.root / "linked").symlink_to(outside, target_is_directory=True)
            skipped = ["skipped link.md: a symbolic link or a path outside the worktree root",
                       "skipped linked/inner.md: a symbolic link or a path outside the worktree root"]
            for mode in ("--dry-run", "--apply"):
                with self.subTest(mode=mode):
                    report = self.run_migration(mode)
                    lines = report.splitlines()
                    for line in skipped:
                        self.assertIn(line, lines)
                    self.assertEqual(target.read_text(encoding="utf-8"), self.OLD_LINE)
                    self.assertEqual((outside / "inner.md").read_text(encoding="utf-8"), self.OLD_LINE)
                    self.assertFalse(any(line.startswith(("link.md:", "linked/inner.md:")) for line in lines), report)
                    self.assertIn("inside.md:1: .code-generation-config/rust-sdk/ -> "
                                  ".code-generation-config/stack/rust-sdk/", lines)
                    expected = self.NEW_LINE if mode == "--apply" else self.OLD_LINE
                    self.assertEqual((self.root / "inside.md").read_text(encoding="utf-8"), expected)
            self.assertIn("summary: 0 file(s), 0 line(s), 0 replacement(s)", self.run_migration("--dry-run"))

    def test_link_loops_and_files_it_cannot_read_or_write_are_reported(self):
        if os.geteuid() == 0:
            self.skipTest("root reads and writes a file whatever its mode")
        with tempfile.TemporaryDirectory() as tmp:
            self.root = Path(tmp) / "repo"
            (self.root / "loop").mkdir(parents=True)
            for name in ("loop/inner.md", "locked.md", "plain.md", "read-only.md"):
                (self.root / name).write_text(self.OLD_LINE, encoding="utf-8")
            subprocess.run(["git", "init", "-q"], cwd=self.root, check=True)
            subprocess.run(["git", "add", "."], cwd=self.root, check=True)
            # The index still lists loop/inner.md after its folder becomes a link to itself.
            shutil.rmtree(self.root / "loop")
            (self.root / "loop").symlink_to("loop")
            (self.root / "locked.md").chmod(0)
            (self.root / "read-only.md").chmod(0o444)
            printed, errors = io.StringIO(), io.StringIO()
            try:
                with redirect_stdout(printed), redirect_stderr(errors):
                    status = migrate_paths.main(["--root", str(self.root), "--apply"])
            finally:
                (self.root / "locked.md").chmod(0o644)
                (self.root / "read-only.md").chmod(0o644)
            # The other files are still written, and the summary counts only them.
            self.assertEqual(status, 1)
            self.assertEqual(errors.getvalue().splitlines(),
                             ["migrate_paths.py: could not read locked.md: Permission denied",
                              "migrate_paths.py: could not write read-only.md: Permission denied"])
            lines = printed.getvalue().splitlines()
            self.assertIn("skipped loop/inner.md: a symbolic link or a path outside the worktree root", lines)
            self.assertIn("summary: 1 file(s), 1 line(s), 1 replacement(s)", lines)
            self.assertFalse(any(line.startswith(("locked.md:", "read-only.md:")) for line in lines), lines)
            self.assertEqual((self.root / "plain.md").read_text(encoding="utf-8"), self.NEW_LINE)
            for name in ("locked.md", "read-only.md"):
                self.assertEqual((self.root / name).read_text(encoding="utf-8"), self.OLD_LINE)

    def test_names_that_are_not_utf8_are_rewritten_and_shown_escaped(self):
        with tempfile.TemporaryDirectory() as tmp:
            self.root = Path(tmp) / "repo"
            self.root.mkdir()
            name = os.fsdecode(b"caf\xe9.md")
            try:
                (self.root / name).write_text(self.OLD_LINE, encoding="utf-8")
            except OSError:
                self.skipTest("this file system refuses a file name that is not UTF-8")
            subprocess.run(["git", "init", "-q"], cwd=self.root, check=True)
            subprocess.run(["git", "add", "."], cwd=self.root, check=True)
            report = self.run_migration("--apply")
            self.assertIn("caf\\xe9.md:1: .code-generation-config/rust-sdk/ -> "
                          ".code-generation-config/stack/rust-sdk/", report.splitlines())
            self.assertEqual((self.root / name).read_text(encoding="utf-8"), self.NEW_LINE)


class RenameCatalogTests(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.root = Path(tmp.name)
        subprocess.run(["git", "init", "-q"], cwd=self.root, check=True)
        config = self.root / ".code-generation-config" / "config" / "project.toml"
        config.parent.mkdir(parents=True)
        config.write_text('name = "samplelib"\ndisplay_name = "Sample Library"\n'
                          'env_prefix = "SAMPLELIB"\nc_prefix = "samplelib"\n', encoding="utf-8")

    def run_rename_check(self):
        subprocess.run(["git", "add", "."], cwd=self.root, check=True)
        stack = scripts_dir.parent
        return subprocess.run(["bash", stack / "repo-scripts" / "rename.sh", "--check"],
                              cwd=self.root, env={**os.environ, "HACHI_STACK_ROOT": str(stack)},
                              text=True, capture_output=True)

    def write_catalog(self, payload):
        path = self.root / "web" / "apps" / "staff-console" / "messages" / "en-GB.json"
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_text(payload, encoding="utf-8")
        return path

    def test_rename_check_accepts_react_web_app_name_message(self):
        self.write_catalog(
            '{\n'
            '  "queue.title": {\n'
            '    "defaultMessage": "Overdue queue",\n'
            '    "description": "Heading of the staff console overdue loan queue page."\n'
            '  },\n'
            '  "app.name": {\n'
            '    "defaultMessage": "Sample Library",\n'
            '    "description": "The product name, the only message whose value expands the display name."\n'
            '  }\n'
            '}\n')
        result = self.run_rename_check()
        self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
        self.assertEqual(result.stdout.strip(), "rename-check: OK")

    def test_rename_check_rejects_display_name_outside_react_web_app_name(self):
        cases = {
            "other message key": (
                '{\n'
                '  "queue.title": {\n'
                '    "defaultMessage": "Sample Library",\n'
                '    "description": "Another message that names the product."\n'
                '  }\n'
                '}\n'),
            "app.name description": (
                '{\n'
                '  "app.name": {\n'
                '    "description": "Sample Library in a description.",\n'
                '    "defaultMessage": "Sample Library"\n'
                '  }\n'
                '}\n'),
        }
        for label, payload in cases.items():
            with self.subTest(case=label):
                self.write_catalog(payload)
                result = self.run_rename_check()
                self.assertEqual(result.returncode, 1, result.stdout + result.stderr)
                self.assertIn("web/apps/staff-console/messages/en-GB.json:", result.stdout)
                self.assertIn("outside the derived-identifier positions", result.stdout)


if __name__ == "__main__":
    unittest.main()
