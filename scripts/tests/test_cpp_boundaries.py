"""Focused C++ boundary regressions using only temporary tracked repositories."""

import os
from pathlib import Path
import subprocess
import tempfile
import unittest


STACK = Path(__file__).resolve().parents[2]
GATE = STACK / "repo-scripts/check_boundaries.sh"


class CppBoundaries(unittest.TestCase):
    def check(self, files, expected=()):
        with tempfile.TemporaryDirectory() as tmp:
            repo = Path(tmp)
            env = dict(PATH=os.environ["PATH"], HOME=tmp, HACHI_STACK_ROOT=str(STACK))
            for name, body in files.items():
                path = repo / name
                path.parent.mkdir(parents=True, exist_ok=True)
                path.write_text(body, encoding="utf-8")
            for command in (["git", "init", "-q"], ["git", "add", "."]):
                subprocess.run(command, cwd=repo, env=env, check=True)
            result = subprocess.run(["bash", str(GATE)], cwd=repo, env=env, text=True,
                                    stdout=subprocess.PIPE, stderr=subprocess.STDOUT, timeout=60)
        self.assertEqual(result.returncode, int(bool(expected)), result.stdout)
        self.assertEqual(result.stdout.count("VIOLATION:"), len(expected), result.stdout)
        for diagnostic in expected:
            self.assertIn(diagnostic, result.stdout)

    def test_installed_surfaces_and_layer_include_roots(self):
        files, failures = {}, []
        for target in ("cpp-backend", "cpp-runtime"):
            path = f"{target}/modules/orders/presentation/src/endpoint.cpp"
            files[path] = '''#include <demo/shared/books/domain/models/item.hpp>
#include "shared/books/domain/models/item.hpp"
#include <books/domain/models/item.hpp>
#include <demo/orders/domain/models/item.hpp>
#include <demo/shared/books/application/dtos/result.hpp>
#include <vendor/shared/books/domain/models/item.hpp>
#include "demo/shared/books/domain/models/item.hpp"
'''
            files[f"{target}/modules/shared/books/domain/include/demo/shared/books/domain/models/item.hpp"] = ""
            files[f"{target}/modules/orders/domain/include/demo/orders/domain/models/item.hpp"] = ""
            files[f"{target}/modules/shared/books/application/include/demo/shared/books/application/dtos/result.hpp"] = ""
            # Only the quoted include resolves to this presentation-local helper.
            files[f"{target}/modules/orders/presentation/src/demo/shared/books/domain/models/item.hpp"] = ""
            for line in range(1, 5):
                failures.append(f"{path}:{line}: forbidden")
        for target, header, surface in (
            ("cpp-runtime", "runtime.hpp", "presentation"),
            ("cpp-sdk", "sdk.hpp", "api"),
        ):
            files[f"{target}/include/demo/{header}"] = ""
            files[f"{target}/modules/shared/books/domain/{header}"] = (
                f'#include <demo/{header}>\n#include "../../../../include/demo/{header}"\n'
            )
            files[f"{target}/src/composition/{header}"] = f'#include <demo/{header}>\n'
            failures.extend([f"domain -> {surface} via 'demo/{header}'",
                             f"domain -> {surface} via '../../../../include/demo/{header}'"])
        files["cpp-runtime/include/books/presentation/exports/facade.hpp"] = (
            '#include <books/domain/models/internal.hpp>\n')
        files["cpp-runtime/include/books/domain/models/internal.hpp"] = ""
        failures.append("presentation -> domain via 'books/domain/models/internal.hpp'")
        files["cpp-runtime/modules/books/domain/item.hpp"] = (
            '#include "books/presentation/exports/facade.hpp"\n')
        failures.append("domain -> presentation via 'books/presentation/exports/facade.hpp'")
        files["cpp-sdk/include/demo/kernel/sdk.hpp"] = ""
        files["cpp-sdk/modules/books/domain/item.hpp"] = '#include <demo/kernel/sdk.hpp>\n'
        self.check(files, failures)

    def test_sdk_same_layer_dependencies(self):
        files, failures = {}, []
        for layer, allowed, wrong in (("api", "shared/common", "shared/core"),
                                      ("application", "shared/core", "shared/common")):
            for owner in ("books", "shared/books"):
                base = f"cpp-sdk/modules/{owner}/{layer}"
                header, links = f"{base}/book.hpp", f"{base}/CMakeLists.txt"
                files[header] = files[links] = ""
                for line, peer in enumerate((owner, allowed, wrong, "loans"), 1):
                    item = f"{peer}/{layer}/item.hpp"
                    files[f"cpp-sdk/modules/{item}"] = ""
                    files[header] += f'#include <{item}>\n'
                    src = owner.replace("/", "_")
                    dst = peer.replace("/", "_")
                    files[links] += f"target_link_libraries({src}_{layer} PRIVATE {dst}_{layer})\n"
                    if peer in (wrong, "loans"):
                        for path in (header, links):
                            failures.append(f"{path}:{line}: forbidden cross-module dependency {owner} -> {peer}")
        self.check(files, failures)

    def test_includes_and_links_obey_the_same_matrix(self):
        files, failures = {}, []
        for target in ("cpp-runtime", "cpp-sdk", "cpp-backend"):
            surface = "api" if target == "cpp-sdk" else "presentation"
            layers = ("domain", "application", "infrastructure", surface)
            allowed = {("application", "domain"), ("infrastructure", "domain"),
                       ("infrastructure", "application"), (surface, "application")}
            for owner in ("books", "shared/books"):
                for src in layers:
                    base = f"{target}/modules/{owner}/{src}"
                    header = f"{base}/example.hpp"
                    links = f"{base}/CMakeLists.txt"
                    files[header] = files[links] = ""
                    for line, dep in enumerate(layers, 1):
                        files[header] += f'#include "books/{dep}/public.hpp"\n'
                        files[links] += f"target_link_libraries(books_{src} PRIVATE books_{dep})\n"
                        if src != dep and (src, dep) not in allowed:
                            for file in (header, links):
                                failures.append(f"{file}:{line}: forbidden S-75/S-76/S-77 C++ layer edge {src} -> {dep}")
        self.check(files, failures)

    def test_layer_slots_and_header_lexer(self):
        path = "cpp-sdk/modules/books/api/surfaces/book.hpp"
        self.check({
            path: '''#include /* contract */ "../../domain/models/book.hpp"
#include "../../domain/models/kernel/id.hpp"
#include <modules/shared/store/infrastructure/adapters/db.hpp>
#include "example/books/domain/models/book.hpp"
#include "loans/domain/models/loan.hpp"
''',
            "cpp-sdk/modules/books/domain/models/book.hpp": "#pragma once\n",
            "cpp-sdk/modules/books/domain/models/kernel/id.hpp": "#pragma once\n",
            "cpp-sdk/modules/loans/domain/models/loan.hpp": "#pragma once\n",
            "cpp-runtime/modules/shared/timer/application/use_case.hh":
                '#include "../infrastructure/clock.hpp"\n',
        }, [
            f"{path}:1: forbidden S-75/S-76/S-77 C++ layer edge api -> domain",
            f"{path}:2: forbidden S-75/S-76/S-77 C++ layer edge api -> domain",
            f"{path}:3: forbidden S-75/S-76/S-77 C++ layer edge api -> infrastructure",
            f"{path}:4: forbidden S-75/S-76/S-77 C++ layer edge api -> domain",
            f"{path}:5: forbidden S-75/S-76/S-77 C++ layer edge api -> domain",
            "use_case.hh:1: forbidden S-75/S-76/S-77 C++ layer edge application -> infrastructure",
        ])

    def test_legal_dependencies_and_inert_text(self):
        self.check({
            "cpp-sdk/modules/books/api/surfaces/book.hpp": '''/*
#include "../../domain/models/book.hpp"
*/
auto sample = R"doc(
#include <modules/books/infrastructure/store.hpp>
)doc";
#include <example/kernel/id.hpp>
#include <example/kernel/books/domain/id.hpp>
#include <modules/books/application/dtos/book.hpp>
#include <vendor/domain/types.hpp>
#include "domain/local.hpp"
''',
            "cpp-sdk/modules/books/api/surfaces/domain/local.hpp": "#pragma once\n",
            "cpp-sdk/modules/books/application/dtos/book.hpp": '#include "../../domain/book.hpp"\n',
            "cpp-backend/modules/shared/web/presentation/web.hpp": "#include <drogon/HttpController.h>\n",
            "cpp-backend/modules/shared/db/infrastructure/db.hpp": "#include <drogon/orm/DbClient.h>\n",
            "cpp-backend/modules/shared/json/presentation/json.hpp": "#include <glaze/glaze.hpp>\n",
            "cpp-runtime/modules/books/domain/book.hpp": "#include <chrono>\n#include <windows.hint>\n",
            "cpp-runtime/modules/books/infrastructure/clock.cpp": "#include <thread>\n",
            "cpp-runtime/src/wiring/main.cpp": '#include <modules/books/domain/book.hpp>\n',
        })

    def test_portable_headers_and_backend_owners(self):
        headers = ["unistd.h", "sys/types.h", "thread", "mutex", "filesystem", "boost/thread.hpp"]
        self.check({
            "cpp-runtime/modules/books/application/run.cpp":
                "".join(f"#include /* host */ <{name}>\n" for name in headers),
            "cpp-backend/modules/books/presentation/api.hpp": "#include <drogon/HttpController.h>\n",
            "cpp-backend/modules/books/infrastructure/db.hpp": "#include <pqxx/pqxx>\n",
            "cpp-backend/modules/books/application/parse.hpp": "#include <simdjson.h>\n",
            "cpp-sdk/modules/shared/core/domain/id.hpp": "#include <sqlite3.h>\n",
        }, [f"host OS/runtime header '{name}'" for name in headers] + [
            "confined to modules/shared/web/presentation",
            "confined to modules/shared/db/infrastructure",
            "confined to modules/shared/json/",
            "external or I/O header 'sqlite3.h'",
        ])

    def test_literal_cmake_links(self):
        self.check({
            "cpp-sdk/modules/books/api/CMakeLists.txt": '''target_link_libraries(
  books_api PUBLIC books_application
  PRIVATE "books_domain" # books_infrastructure
)
# target_link_libraries(books_domain PRIVATE books_api)
message("target_link_libraries(books_domain PRIVATE books_api)")
#[=[
target_link_libraries(books_domain PRIVATE books_api)
]=]
''',
            "cpp-runtime/CMakeLists.txt":
                "TARGET_LINK_LIBRARIES(shared_time_infrastructure PRIVATE books_presentation)\n",
            "cpp-backend/CMakeLists.txt":
                "target_link_libraries(books_domain PRIVATE books_application)\n",
        }, [
            "CMakeLists.txt:3: forbidden S-75/S-76/S-77 C++ layer edge api -> domain",
            "infrastructure -> presentation via 'books_presentation'",
            "domain -> application via 'books_application'",
        ])


if __name__ == "__main__":
    unittest.main()
