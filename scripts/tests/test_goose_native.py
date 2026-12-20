"""Opt in with GOOSE=/path/to/goose and optionally GOOSE_CC=/path/to/cc.

Link the real rendered extern declarations only against local C doubles.
"""

import os
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile
import unittest

if __package__:
    from . import test_goose_runtime as runtime, test_goose_sdk_backend as examples
else:
    import test_goose_runtime as runtime
    import test_goose_sdk_backend as examples


FIXTURES = Path(__file__).resolve().with_name("fixtures")


class GooseNativeExamples(unittest.TestCase):
    def setUp(self):
        goose = shutil.which(os.environ.get("GOOSE", ""))
        if not goose:
            self.skipTest("Set GOOSE to the Goose language compiler")
        candidates = [os.environ["GOOSE_CC"]] if "GOOSE_CC" in os.environ else ["cc", "clang", "gcc"]
        cc = next((path for name in candidates if (path := shutil.which(name))), None)
        if not cc:
            self.skipTest("Native interoperability requires a C compiler")
        self.goose, self.cc = os.path.abspath(goose), os.path.abspath(cc)

    def prepare(self, tmp, source):
        self.assertFalse(list(tmp.rglob("*.build")))
        shutil.copyfile(FIXTURES / "goose_bridges.c", source.with_name("goose_bridges.c"))
        source.with_suffix(".build").write_text('c_sources = ["goose_bridges.c"];\n')
        self.env = dict(HOME=str(tmp), TMPDIR=str(tmp), GOOSE_HOME=str(tmp / ".goose"), PATH=os.defpath)
        self.cwd = source.parent

    def run_command(self, *args, code=0):
        result = subprocess.run(args, cwd=self.cwd, env=self.env, capture_output=True,
                                text=True, timeout=60)
        self.assertEqual(result.returncode, code, result.stdout + result.stderr)
        return result.stdout

    def test_native_entries(self):
        for tree in ("modules", "shared"):
            for target in ("runtime", "backend"):
                with self.subTest(tree=tree, target=target), tempfile.TemporaryDirectory() as d:
                    tmp = Path(d)
                    if target == "runtime":
                        source = runtime.materialize(tmp, tree, native=True, entry=True)
                        cases = ("ok", "stop", "poll", "save", "store", "open", "close")
                        arguments = []
                    else:
                        source = examples.materialize(tmp, "goose-backend", tree)
                        cases = ("ok", "stop", "poll", "send", "pool", "bind", "handle")
                        arguments = ["8080"]
                    self.prepare(tmp, source)
                    self.run_command(self.goose, "format", "--check", ".")
                    for mode in ("--debug", "-O2"):
                        exe = tmp / ("server" + mode + (".exe" if os.name == "nt" else ""))
                        self.run_command(self.goose, "build", "--offline", mode, "--cc", self.cc,
                                         "-o", exe, source)
                        if target == "backend":
                            for port in ([], ["0"], ["65536"], ["x"]):
                                self.run_command(exe, *port, code=2)
                        for case in cases:
                            with self.subTest(mode=mode, case=case):
                                self.env["GOOSE_TEST_" + target.upper()] = case
                                status = 0 if case in ("ok", "stop") else 1
                                output = self.run_command(exe, *arguments, code=status)
                                self.assertEqual(output, target + " verified\n")

    def test_offline_bridges(self):
        for tree in ("modules", "shared"):
            for target in ("goose-runtime", "goose-sdk", "goose-backend"):
                with self.subTest(tree=tree, target=target), tempfile.TemporaryDirectory() as d:
                    tmp = Path(d)
                    if target == "goose-runtime":
                        source = runtime.materialize(tmp, tree, native=True)
                    else:
                        root = examples.materialize(tmp, target, tree)
                        client = examples.SDK if target == "goose-sdk" else examples.BACKEND
                        source = examples.exercise(root, client)
                    self.prepare(tmp, source)
                    for mode in ("--debug", "-O2"):
                        with self.subTest(mode=mode):
                            exe = tmp / ("verify" + mode + (".exe" if os.name == "nt" else ""))
                            self.run_command(self.goose, "build", "--offline", mode, "--cc", self.cc,
                                             "-o", exe, source)
                            self.run_command(exe)

    @unittest.skipUnless(sys.platform in ("darwin", "linux"), "Requires a macOS or Linux linker")
    def test_shared_sdk_client(self):
        origin = "@executable_path" if sys.platform == "darwin" else "$ORIGIN"
        for tree in ("modules", "shared"):
            with self.subTest(tree=tree), tempfile.TemporaryDirectory() as d:
                tmp = Path(d)
                sdk = examples.materialize(tmp, "goose-sdk", tree)
                self.prepare(tmp, sdk)
                self.run_command(self.goose, "format", "--check", ".")
                (sdk.parent / "api").mkdir(exist_ok=True)
                self.run_command(self.goose, "build", "--offline", "--cc", self.cc,
                                 "--shared", "--header", "api/generated_sdk.h", sdk.name)
                exe = sdk.with_name("client")
                self.run_command(self.cc, "-std=c17", "-Iapi", FIXTURES / "goose_sdk_client.c",
                                 "-L.", "-lsdk", f"-Wl,-rpath,{origin}", "-o", exe)
                self.run_command(exe)


if __name__ == "__main__":
    unittest.main()
