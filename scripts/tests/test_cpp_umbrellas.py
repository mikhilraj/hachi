"""Test the two public C++ umbrella paths using tracked, isolated fixtures."""
from pathlib import Path
import subprocess
import tempfile
import unittest

GATE = Path(__file__).resolve().parents[2] / "repo-scripts/check_module_files.sh"


class CppUmbrellas(unittest.TestCase):
    def test_public_headers_are_reexports(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            subprocess.run(["git", "init", "-q"], cwd=root, check=True)
            sdk = root / "cpp-sdk/include/books/sdk.hpp"
            runtime = root / "cpp-runtime/include/books/runtime.hpp"
            for path in (sdk, runtime):
                path.parent.mkdir(parents=True)
            sdk.write_text('/* header */\n#pragma once\n#include "api.hpp"\nnamespace pub = ::books::api;\n')
            runtime.write_text('#ifndef BOOKS_H\n#define BOOKS_H\n#include <books/core.hpp>\n#endif\n')
            (sdk.parent / "api.hpp").write_text("#pragma once\ninline int run() { return 1; }\n")
            subprocess.run(["git", "add", "."], cwd=root, check=True)
            for path, source in [
                (sdk, None),
                (sdk, '#pragma once\n#include "api.hpp" /* comment */ int run();\n'),
                (sdk, '#pragma once\n/* fake\n*/ inline int run() { return 1; }\n'),
                (sdk, '#include "api.hpp"\n'),
                (runtime, '#ifndef BOOKS_H\n#define OTHER\n#endif\n'),
                (runtime, '#ifndef BOOKS_H\n#define BOOKS_H\n'),
                (runtime, '#pragma once\nnamespace b = books; void run();\n'),
            ]:
                with self.subTest(source=source):
                    saved = path.read_text()
                    if source is not None:
                        path.write_text(source)
                    result = subprocess.run(["bash", GATE], cwd=root, capture_output=True, text=True)
                    path.write_text(saved)
                    self.assertEqual(result.returncode, int(source is not None), result.stdout + result.stderr)
                    if source is not None:
                        self.assertIn(str(path.relative_to(root)), result.stdout)
                        self.assertIn("C++ umbrella", result.stdout)
