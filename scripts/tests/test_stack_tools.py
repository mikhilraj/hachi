"""Regression tests for the structure-map generators and the path migration."""

import io
import json
import shutil
import subprocess
import sys
import tempfile
import unittest
from contextlib import redirect_stdout
from importlib.util import find_spec
from pathlib import Path

scripts_dir = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(scripts_dir.parent))
# A regular package named scripts in the caller can shadow this namespace package.
if str(scripts_dir) in (find_spec("scripts").submodule_search_locations or ()):
    from scripts import make_explorer, make_structures_html, migrate_paths
else:
    sys.path.insert(0, str(scripts_dir))
    import make_explorer
    import make_structures_html
    import migrate_paths

# Responses that arrive out of order: the newer response first, then the older one; and an
# older request that fails while a newer one is still pending.
EXPLORER_RACE = r"""
const vm = require('node:vm');
const elements = {};
function stub(id) {
  return { id, textContent: '', className: '', style: {}, children: [],
           appendChild(child) { this.children.push(child); }, classList: { add() {}, remove() {} } };
}
globalThis.document = {
  getElementById: id => (elements[id] ||= stub(id)),
  createElement: () => stub(''),
  querySelectorAll: () => [],
};
globalThis.location = { hash: '' };
const requests = [];
globalThis.fetch = (url, options) => new Promise((resolve, reject) => requests.push({ url, options, resolve, reject }));
vm.runInThisContext(require('node:fs').readFileSync(process.argv[2], 'utf8'));
const tick = () => new Promise(done => setTimeout(done, 0));
const response = text => ({ ok: true, status: 200, text: async () => text });
(async () => {
  const view = () => [elements.path.textContent, elements.content.textContent];
  load('docs/b.txt', stub(''));
  load('docs/c.md', stub(''));
  requests[1].resolve(response('text of c.md'));
  await tick();
  const newer = view();
  requests[0].resolve(response('text of b.txt'));
  await tick();
  const stale = view();
  load('docs/d.md', stub(''));
  load('docs/e.md', stub(''));
  requests[2].reject(new Error('late failure'));
  await tick();
  const pending = view();
  console.log(JSON.stringify({ newer, stale, pending, aborted: requests.map(r => r.options.signal.aborted) }));
})();
"""


class ExplorerTests(unittest.TestCase):
    def test_only_the_newest_request_writes_the_viewer(self):
        page = make_explorer.explorer_html(["docs/b.txt", "docs/c.md", "docs/d.md", "docs/e.md"], ["docs"])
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
        state = json.loads(result.stdout)
        self.assertEqual(state["newer"], ["docs/c.md", "text of c.md"])
        self.assertEqual(state["stale"], ["docs/c.md", "text of c.md"])
        self.assertEqual(state["pending"], ["docs/e.md", "loading…"])
        self.assertEqual(state["aborted"], [True, True, True, False])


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


class MigratePathsTests(unittest.TestCase):
    OLD_LINE = "see .code-generation-config/rust-sdk/README.md\n"
    NEW_LINE = "see .code-generation-config/stack/rust-sdk/README.md\n"

    def run_migration(self, *args):
        printed = io.StringIO()
        with redirect_stdout(printed):
            self.assertEqual(migrate_paths.main(["--root", str(self.root), *args]), 0)
        return printed.getvalue()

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


if __name__ == "__main__":
    unittest.main()
