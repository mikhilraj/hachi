"""Focused C target boundary regressions using only temporary tracked repositories."""

import os
from pathlib import Path
import subprocess
import tempfile
import unittest


STACK = Path(__file__).resolve().parents[2]
GATE = STACK / "repo-scripts/check_boundaries.sh"


class CTargetBoundaries(unittest.TestCase):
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
        for target in ("c-backend", "c-runtime"):
            path = f"{target}/modules/orders/presentation/src/endpoint.c"
            files[path] = '''#include <demo/shared/books/domain/models/item.h>
#include "shared/books/domain/models/item.h"
#include <books/domain/models/item.h>
#include <demo/orders/domain/models/item.h>
#include <demo/shared/books/application/dtos/result.h>
#include <vendor/shared/books/domain/models/item.h>
#include "demo/shared/books/domain/models/item.h"
'''
            files[f"{target}/modules/shared/books/domain/include/demo/shared/books/domain/models/item.h"] = ""
            files[f"{target}/modules/orders/domain/include/demo/orders/domain/models/item.h"] = ""
            files[f"{target}/modules/shared/books/application/include/demo/shared/books/application/dtos/result.h"] = ""
            # Only the quoted include resolves to this presentation-local helper.
            files[f"{target}/modules/orders/presentation/src/demo/shared/books/domain/models/item.h"] = ""
            for line in range(1, 5):
                failures.append(f"{path}:{line}: forbidden")
        for target, header, surface in (
            ("c-runtime", "runtime.h", "presentation"),
            ("c-sdk", "sdk.h", "api"),
            ("c-sdk", "sdk_factory.h", "api"),
        ):
            files[f"{target}/include/demo/{header}"] = ""
            files[f"{target}/modules/shared/books/domain/{header}"] = (
                f'#include <demo/{header}>\n#include "../../../../include/demo/{header}"\n'
            )
            files[f"{target}/src/composition/{header}"] = f'#include <demo/{header}>\n'
            failures.extend([f"domain -> {surface} via 'demo/{header}'",
                             f"domain -> {surface} via '../../../../include/demo/{header}'"])
        files["c-runtime/include/books/presentation/exports/facade.h"] = (
            '#include <books/domain/models/internal.h>\n')
        files["c-runtime/include/books/domain/models/internal.h"] = ""
        failures.append("presentation -> domain via 'books/domain/models/internal.h'")
        files["c-runtime/modules/books/domain/item.h"] = (
            '#include "books/presentation/exports/facade.h"\n')
        failures.append("domain -> presentation via 'books/presentation/exports/facade.h'")
        files["c-sdk/include/demo/kernel/sdk.h"] = ""
        files["c-sdk/modules/books/domain/item.h"] = '#include <demo/kernel/sdk.h>\n'
        self.check(files, failures)

    def test_sdk_same_layer_dependencies(self):
        files, failures = {}, []
        for layer, allowed, wrong in (("api", "shared/common", "shared/core"),
                                      ("application", "shared/core", "shared/common")):
            for owner in ("books", "shared/books"):
                base = f"c-sdk/modules/{owner}/{layer}"
                header, links = f"{base}/book.h", f"{base}/CMakeLists.txt"
                files[header] = files[links] = ""
                for line, peer in enumerate((owner, allowed, wrong, "loans"), 1):
                    item = f"{peer}/{layer}/item.h"
                    files[f"c-sdk/modules/{item}"] = ""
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
        for target in ("c-runtime", "c-sdk", "c-backend"):
            surface = "api" if target == "c-sdk" else "presentation"
            layers = ("domain", "application", "infrastructure", surface)
            allowed = {("application", "domain"), ("infrastructure", "domain"),
                       ("infrastructure", "application"), (surface, "application")}
            for owner in ("books", "shared/books"):
                module = owner.replace("/", "_")
                for src in layers:
                    base = f"{target}/modules/{owner}/{src}"
                    header = f"{base}/example.h"
                    links = f"{base}/CMakeLists.txt"
                    files[header] = files[links] = ""
                    for line, dep in enumerate(layers, 1):
                        files[header] += f'#include "books/{dep}/public.h"\n'
                        files[links] += f"target_link_libraries({module}_{src} PRIVATE {module}_{dep})\n"
                        if src != dep and (src, dep) not in allowed:
                            for file in (header, links):
                                failures.append(f"{file}:{line}: forbidden S-78/S-79/S-80 C layer edge {src} -> {dep}")
        self.check(files, failures)

    def test_lexer_and_physical_paths(self):
        path = "c-sdk/modules/books/api/surfaces/book.h"
        self.check({
            path: '''#include /* public */ "../../domain/models/book.h"
#include "../../domain/models/kernel/id.h"
/*
#include "../../domain/models/book.h"
*/
#include <demo/kernel/id.h>
#include <vendor/domain/header.h>
#include "domain/local.h"
''',
            "c-sdk/modules/books/domain/models/book.h": "#pragma once\n",
            "c-sdk/modules/books/domain/models/kernel/id.h": "#pragma once\n",
            "c-sdk/modules/books/api/surfaces/domain/local.h": "#pragma once\n",
            "c/modules/books/domain/value.h": "#include <time.h>\n#include <modules/books/api/a.h>\n",
        }, [f"{path}:{line}: forbidden S-78/S-79/S-80 C layer edge api -> domain" for line in (1, 2)])

    def test_kernel_and_cross_module_paths(self):
        path = "c-sdk/modules/books/application/read.c"
        self.check({
            "c-sdk/include/demo/kernel/id.h": "#include <books/domain/id.h>\n#include <curl/curl.h>\n",
            "c-sdk/kernel/base.h": "#include <modules/books/domain/id.h>\n",
            "c-sdk/modules/books/domain/id.h": "#pragma once\n",
            "c-sdk/modules/loans/domain/id.h": "#pragma once\n",
            path: '''#include <modules/loans/domain/id.h>
#include "loans/domain/id.h"
#include "../../loans/domain/id.h"
#include <modules/loans/private.h>
#include <shared/core/domain/id.h>
#include <modules/shared/core/public.h>
''',
            "c-sdk/CMakeLists.txt": "target_link_libraries(books_application PRIVATE loans_domain)\n",
        }, [
            "kernel/id.h:1: SDK kernel must not depend on module",
            "kernel/id.h:2: 'curl/curl.h' is confined to modules/shared/transport/infrastructure",
            "kernel/base.h:1: SDK kernel must not depend on module",
            "CMakeLists.txt:1: forbidden cross-module dependency books -> loans",
        ] + [f"{path}:{line}: forbidden cross-module dependency books -> loans" for line in (1, 2, 3, 4)])

    def test_portability_and_backend_owners(self):
        headers = ("sys/types.h", "threads.h", "time.h", "fcntl.h", "stdio.h", "unistd.h", "uv.h")
        files, failures = {}, []
        for layer in ("domain", "application", "presentation"):
            path = f"c-runtime/modules/books/{layer}/book.h"
            files[path] = "".join(f"#include /* host */ <{name}>\n" for name in headers)
            for line, name in enumerate(headers, 1):
                failures.append(f"{path}:{line}: host OS/runtime header '{name}'")
        files.update({
            "c-sdk/modules/books/application/load.c": "#include <sys/socket.h>\n",
            "c-backend/modules/books/presentation/api.h": "#include <h2o.h>\n",
            "c-backend/modules/books/infrastructure/db.h": "#include <libpq-fe.h>\n",
            "c-backend/modules/shared/db/infrastructure/db.h": "#include <libpq-fe.h>\n",
            "c-backend/modules/shared/web/presentation/http.h": "#include <h2o.h>\n",
            "c-backend/modules/shared/json/presentation/json.h": "#include <yyjson.h>\n",
            "c-backend/modules/shared/json/infrastructure/json.c": "#include <yyjson.h>\n",
        })
        self.check(files, failures + [
            "external or I/O header 'sys/socket.h'",
            "'h2o.h' is confined to modules/shared/web/presentation",
            "'libpq-fe.h' is confined to modules/shared/db/infrastructure",
        ])

    def test_sdk_and_runtime_library_owners(self):
        files, failures = {}, []
        for language in ("c", "cpp"):
            for family in ("sdk", "runtime"):
                root = f"{language}-{family}/modules"
                suffix = "h" if language == "c" else "hpp"
                libs = {"storage": ["sqlite3.h"]}
                if family == "sdk":
                    libs["transport"] = ["curl/curl.h"]
                    if language == "cpp":
                        libs["transport"].extend(["boost/asio.hpp", "boost/beast.hpp"])
                    codec = "contracts"
                else:
                    codec = "gateway"
                    libs[codec] = ["uv.h" if language == "c" else "boost/asio.hpp"]
                libs.setdefault(codec, []).extend(["yyjson.h"] if language == "c"
                                                   else ["simdjson.h", "glaze/glaze.hpp"])
                if language == "cpp":
                    libs["storage"].append("SQLiteCpp/SQLiteCpp.h")
                for owner, headers in libs.items():
                    body = "".join(f"#include <{name}>\n" for name in headers)
                    files[f"{root}/shared/{owner}/infrastructure/lib.{suffix}"] = body
                    path = f"{root}/books/infrastructure/{owner}.{suffix}"
                    files[path] = body
                    for line, name in enumerate(headers, 1):
                        failures.append(f"{path}:{line}: '{name}' is confined to modules/shared/{owner}/infrastructure")
        self.check(files, failures)

    def test_literal_links_and_backend_only_contracts(self):
        self.check({
            "c-sdk/CMakeLists.txt": '''target_link_libraries(shared_transport_infrastructure PRIVATE CURL::libcurl)
target_link_libraries(books_api
  PRIVATE "CURL::libcurl" SQLite::SQLite3 yyjson::yyjson
)
# target_link_libraries(books_api PRIVATE books_domain)
''',
            "c-runtime/modules/books/presentation/exports/view.c":
                "#include <contracts/crates/shared/api/presentation/include/backend.h>\n",
            "cpp-runtime/src/wiring/app.cpp":
                '#include "../../../contracts/crates/shared/api/presentation/include/backend.h"\n'
                '#include <contracts/crates/shared/api/domain/include/types.h>\n',
            "contracts/crates/shared/api/presentation/include/backend.h": "#pragma once\n",
            "contracts/crates/shared/api/domain/include/types.h": "#pragma once\n",
            "cpp-runtime/CMakeLists.txt": "target_link_libraries(app PRIVATE shared-api-presentation)\n",
            "c-runtime/CMakeLists.txt": "target_link_libraries(app PRIVATE shared_api_presentation)\n",
        }, [
            "'CURL::libcurl' is confined to modules/shared/transport/infrastructure",
            "'SQLite::SQLite3' is confined to modules/shared/storage/infrastructure",
            "'yyjson::yyjson' is confined to modules/shared/contracts/infrastructure",
            "view.c:1: backend-only presentation contract",
            "app.cpp:1: backend-only presentation contract",
            "cpp-runtime/CMakeLists.txt:1: backend-only presentation contract",
            "c-runtime/CMakeLists.txt:1: backend-only presentation contract",
        ])


if __name__ == "__main__":
    unittest.main()
