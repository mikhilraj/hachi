"""Check public C re-export headers in a temporary consumer repository."""

from pathlib import Path
import subprocess
import tempfile
import unittest

GATE = Path(__file__).resolve().parents[2] / "repo-scripts/check_module_files.sh"


class CUmbrellas(unittest.TestCase):
    def test_reexports(self):
        linkage = '#ifdef __cplusplus\nextern "C" {\n#endif\n#include "item.h"\n#ifdef __cplusplus\n}\n#endif'
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            subprocess.run(["git", "init", "-q"], cwd=root, check=True)
            sdk = root / "c-sdk/include/books/sdk.h"
            runtime = root / "c-runtime/include/books/runtime.h"
            for header in (sdk, runtime):
                header.parent.mkdir(parents=True)
                header.write_text('#ifndef BOOKS_H\n#define BOOKS_H\n#include "item.h"\n#endif\n')
            subprocess.run(["git", "add", "."], cwd=root, check=True)
            for path, body, valid in [
                (sdk, linkage, True),
                (sdk, linkage.replace("}\n", ""), False),
                (sdk, "int run(void);", False),
                (runtime, '#include "item.h"', True),
                (runtime, "static inline int run(void) { return 1; }", False),
                (runtime, "namespace api = ::books;", False),
            ]:
                with self.subTest(body=body):
                    saved = path.read_text()
                    path.write_text(f"#ifndef BOOKS_H\n#define BOOKS_H\n{body}\n#endif\n")
                    result = subprocess.run(["bash", GATE], cwd=root, capture_output=True, text=True)
                    path.write_text(saved)
                    self.assertEqual(result.returncode, int(not valid), result.stdout + result.stderr)
                    if not valid:
                        self.assertIn("C umbrella", result.stdout)
