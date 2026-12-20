"""Goose boundary checks in isolated Git repositories.

Set GOOSE to the Aardappel compiler to typecheck every case offline before
running the gate. No fixture code is executed.
"""

import os
from pathlib import Path
import subprocess
import tempfile
import unittest


STACK = Path(__file__).resolve().parents[2]
GATE = STACK / "repo-scripts/check_boundaries.sh"


class GooseBoundaries(unittest.TestCase):
    def check(self, files, expected=()):
        with tempfile.TemporaryDirectory() as tmp:
            repo = Path(tmp)
            env = dict(PATH=os.environ["PATH"], HOME=tmp, GOOSE_HOME=str(repo / ".goose"),
                       HACHI_STACK_ROOT=str(STACK))
            for name, body in files.items():
                path = repo / name
                path.parent.mkdir(parents=True, exist_ok=True)
                path.write_text(body, encoding="utf-8")
            for command in (["git", "init", "-q"], ["git", "add", "."]):
                subprocess.run(command, cwd=repo, env=env, check=True)
            if compiler := os.environ.get("GOOSE"):
                for root in sorted(p for p in files if p.endswith(("/main.goose", "/sdk.goose"))):
                    result = subprocess.run([compiler, "check", "--offline", root], cwd=repo,
                                            env=env, text=True, capture_output=True, timeout=30)
                    self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
            result = subprocess.run(["bash", str(GATE)], cwd=repo, env=env, text=True,
                                    stdout=subprocess.PIPE, stderr=subprocess.STDOUT, timeout=60)
        self.assertEqual(result.returncode, int(bool(expected)), result.stdout)
        self.assertEqual(result.stdout.count("VIOLATION:"), len(expected), result.stdout)
        for diagnostic in expected:
            self.assertIn(diagnostic, result.stdout)

    def test_feature_and_shared_layer_matrix(self):
        files, failures = {}, []
        for target in ("goose-backend", "goose-sdk", "goose-runtime"):
            surface = "api" if target == "goose-sdk" else "presentation"
            layers = ("domain", "application", "infrastructure", surface)
            allowed = {("application", "domain"), ("infrastructure", "domain"),
                       ("infrastructure", "application"), (surface, "application")}
            imports = []
            for module in ("books", "shared.core"):
                prefix = f"modules.{module}"
                for src in layers:
                    base = f"{target}/{prefix.replace('.', '/')}/{src}"
                    imports.append(f"import {prefix}.{src}.entry;\n")
                    path = f"{base}/entry.goose"
                    files[f"{base}/leaf.goose"] = "// Leaf module.\n"
                    files[path] = ""
                    for line, dep in enumerate(layers, 1):
                        files[path] += f"import {prefix}.{dep}.leaf;\n"
                        if src != dep and (src, dep) not in allowed:
                            failures.append(f"{path}:{line}: forbidden S-81/S-82/S-83 Goose layer edge {src} -> {dep}")
            files[f"{target}/main.goose"] = "".join(imports) + "fn main() {}\n"
        self.check(files, failures)

    def test_shared_sdk_layer_owners_and_runtime_direction(self):
        files, failures = {}, []
        imports = []
        for owner in ("books", "shared.books"):
            for layer, allowed, wrong in (("api", "shared.common", "shared.core"),
                                          ("application", "shared.core", "shared.common")):
                module = f"modules.{owner}.{layer}.entry"
                imports.append(f"import {module};\n")
                source = "goose-sdk/" + module.replace(".", "/") + ".goose"
                files[source] = ""
                for line, peer in enumerate((owner, allowed, wrong, "loans"), 1):
                    name = f"modules.{peer}.{layer}.leaf"
                    files[f"goose-sdk/{name.replace('.', '/')}.goose"] = "// Leaf.\n"
                    files[source] += f"import {name};\n"
                    if peer in (wrong, "loans"):
                        failures.append(f"{source}:{line}: forbidden cross-module Goose import")
        files["goose-sdk/sdk.goose"] = "".join(imports) + "fn main() {}\n"
        files["goose-runtime/main.goose"] = "import modules.shared.core.application.entry;\nfn main() {}\n"
        source = "goose-runtime/modules/shared/core/application/entry.goose"
        files[source] = "import modules.shared.types.domain.item;\nimport modules.books.domain.item;\n"
        files["goose-runtime/modules/shared/types/domain/item.goose"] = "// Shared type.\n"
        files["goose-runtime/modules/books/domain/item.goose"] = "// Feature type.\n"
        failures.append(f"{source}:2: forbidden cross-module Goose import")
        self.check(files, failures)

    def test_import_tokens_and_kernel_name_inside_domain(self):
        path = "goose-sdk/modules/books/api/surface.goose"
        self.check({
            "goose-sdk/sdk.goose": "import modules.books.api.surface;\nexport fn identity() -> i32 { return 1; }\n",
            path: """import
    modules.books.domain.one;
import std; import modules.books.domain.two;
import modules.books./* detail */domain.three;
import modules.books. domain . four;
import modules.books.domain.kernel.five;
""",
            **{f"goose-sdk/modules/books/domain/{leaf}.goose": "// Value type.\n"
               for leaf in ("one", "two", "three", "four", "kernel/five")},
        }, [f"{path}:{line}:" for line in (1, 3, 4, 5, 6)])

    def test_legal_local_imports_comments_and_strings(self):
        self.check({
            "goose-sdk/main.goose": "import modules.books.api.surface;\nfn main() {}\n",
            "goose-sdk/modules/books/api/surface.goose": '''import .domain.local;
import kernel.domain.identity;
import modules.shared.core.application.domain.dto;
/* outer
    /* nested */
    import modules.books.domain.missing;
    extern fn missing();
*/
fn sample() {
    let text = """
import modules.books.infrastructure.store;
extern fn fictional();
""";
}
''',
            "goose-sdk/modules/books/api/domain/local.goose": "// API-local helper.\n",
            "goose-sdk/kernel/domain/identity.goose": "// Kernel value type.\n",
            "goose-sdk/modules/shared/core/application/domain/dto.goose": "// DTO.\n",
        })

    def test_kernel_and_cross_module(self):
        self.check({
            "goose-sdk/main.goose": "import kernel.identity;\nimport api.public_surface;\nimport modules.books.application.read;\nfn main() {}\n",
            "goose-sdk/api/public_surface.goose": "import modules.books.domain.id;\n",
            "goose-sdk/kernel/identity.goose":
                "import modules.shared.core.domain.value;\nimport std; import modules.books.domain.id;\n",
            "goose-sdk/modules/books/application/read.goose":
                "import modules.shared.core.domain.value;\nimport modules.loans.domain.id;\n"
                "import modules . sales . domain . id;\n",
            "goose-sdk/modules/shared/core/domain/value.goose": "// Shared.\n",
            **{f"goose-sdk/modules/{module}/domain/id.goose": "// Feature value.\n"
               for module in ("books", "loans", "sales")},
        }, ["api/public_surface.goose:1:", "kernel/identity.goose:1:", "kernel/identity.goose:2:",
            "application/read.goose:2:", "application/read.goose:3:"])

    def test_portable_core_and_native_calls(self):
        files, failures = {}, []
        imports = []
        for layer in ("domain", "application", "presentation", "infrastructure"):
            imports.append(f"import modules.books.{layer}.host;\n")
            path = f"goose-runtime/modules/books/{layer}/host.goose"
            files[path] = f'import os;\nfn {layer}_probe() -> bool {{ return file_exists("state"); }}\n'
            if layer != "infrastructure":
                failures.append(f"{path}:")
        files["goose-runtime/main.goose"] = "".join(imports) + "fn main() {}\n"
        self.check(files, failures)

    def test_shared_host_symbols_and_threads(self):
        self.check({
            "goose-runtime/main.goose":
                "import modules.shared.gateway.infrastructure.bridge;\n"
                "import modules.books.domain.model;\nfn main() {}\n",
            "goose-runtime/modules/shared/gateway/infrastructure/bridge.goose": "import os;\n",
            "goose-runtime/modules/books/domain/model.goose": '''
fn exists() -> bool { return file_exists("state"); }
fn count() -> i64 { return hardware_threads(); }
''',
            "goose-sdk/main.goose": "import kernel.identity;\nfn main() {}\n",
            "goose-sdk/kernel/identity.goose": "import os;\nfn now() -> i64 { return time_ns(); }\n",
        }, ["domain/model.goose:2:", "domain/model.goose:3:", "kernel/identity.goose:1:"])

    def test_pure_local_os_and_native_adapters(self):
        files = {
            "goose-runtime/os.goose": "fn local_id() -> i32 { return 1; }\n",
            "goose-runtime/modules/books/domain/model.goose":
                "import os;\nfn identifier() -> i32 { return local_id(); }\n",
        }
        for target, owners in {
            "goose-backend": ("web/presentation", "json/presentation", "json/infrastructure", "db/infrastructure"),
            "goose-sdk": ("transport/infrastructure", "contracts/infrastructure", "storage/infrastructure"),
            "goose-runtime": ("gateway/infrastructure", "storage/infrastructure"),
        }.items():
            imports = ["import modules.books.domain.model;\n"] if target == "goose-runtime" else []
            for owner in owners:
                path = f"{target}/modules/shared/{owner}/bridge"
                imports.append(f"import modules.shared.{owner.replace('/', '.')}.bridge;\n")
                files[f"{path}.goose"] = f"extern fn {owner.replace('/', '_')}_bridge();\n"
                files[f"{path}.build"] = "c_libs = [];\n"
            files[f"{target}/main.goose"] = "".join(imports) + "fn main() {}\n"
            files[f"{target}/main.build"] = "c_libs = [];\n"
        self.check(files)

    def test_native_declaration_tokens_and_sidecars(self):
        path = "goose-runtime/modules/shared/time/presentation/clock.goose"
        self.check({
            "goose-runtime/main.goose": "import modules.shared.time.presentation.clock;\nfn main() {}\n",
            path: '''extern fn direct();
extern /* ffi */ fn commented();
extern
    fn multiline();
extern "lib" { fn native_call(); }
''',
            "goose-runtime/modules/shared/time/presentation/clock.build": "",
        }, [f"{path}:{line}:" for line in (1, 2, 3, 5)] + ["presentation/clock.build:1:"])


if __name__ == "__main__":
    unittest.main()
