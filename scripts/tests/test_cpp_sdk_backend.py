"""Render and link the C++ SDK and backend examples without network or service dependencies."""

import os
from pathlib import Path
import re
import shlex
import shutil
import subprocess
import tempfile
import tomllib
import unittest

if __package__:
    from .native_headers import install_headers
else:
    from native_headers import install_headers


STACK = Path(__file__).resolve().parents[2]
SLOTS = {
    "project": "demo", "module": "books", "date": "2026-12-19",
    "author": "Author", "reviewer": "Reviewer", "domain_expert": "Expert",
    "VALIDATION_ERROR_CODE": "bad-input", "NOT_FOUND_ERROR_CODE": "missing",
    "CONFLICT_ERROR_CODE": "conflict", "UNAVAILABLE_ERROR_CODE": "unavailable",
    "INTERNAL_ERROR_CODE": "internal",
}


def render(text):
    return re.sub(r"\{([A-Za-z_]\w*)\}", lambda match: SLOTS[match[1]], text)


def materialize(work, name, tree):
    """Use the target's own paths, naming metadata and template body."""
    target = STACK / name
    base = target / "code-structures/cpp"
    for path in sorted(base.rglob("*.toml")):
        doc = tomllib.loads(path.read_text(encoding="utf-8"))
        meta = doc["metadata"]
        if meta["category"] == "umbrella":
            continue
        layer = meta["layer"]
        module = SLOTS["module"]
        if layer in ("composition_root", "kernel"):
            category = layer
            key = "bootstrap_dir" if name == "cpp-backend" else "root"
        elif meta["category"] == "dependency_owner":
            category = "infrastructure/adapters"
            key = "shared_path"
            module = "clock" if name == "cpp-backend" else "transport"
        else:
            if not path.is_relative_to(base / tree):
                continue
            category = layer + "/" + meta["category"]
            key = "shared_path" if tree == "shared" else "app_path"
        layout = target / "folder-structures" / (category + ".toml")
        pattern = tomllib.loads(layout.read_text(encoding="utf-8"))["paths"][key]
        output = work / render(pattern.replace("{module}", module)) / meta["file_name"]
        output.parent.mkdir(parents=True, exist_ok=True)
        with output.open("x", encoding="utf-8") as stream:
            stream.write(render(doc["template"]["code"]))


class TemplateTests(unittest.TestCase):
    def test_shared_mirrors(self):
        for target in ("cpp-backend", "cpp-sdk"):
            base = STACK / target / "code-structures/cpp"
            for path in (base / "modules").rglob("*.toml"):
                mirror = base / "shared" / path.relative_to(base / "modules")
                expected = path.read_text().replace("comment-structures/modules/",
                                                    "comment-structures/shared/")
                self.assertEqual(expected, mirror.read_text(), path)


class CppExampleTests(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        options = [os.environ["CXX"]] if os.environ.get("CXX") else ["c++", "clang++", "g++"]
        for option in options:
            cmd = shlex.split(option)
            if not cmd or not shutil.which(cmd[0]):
                continue
            flags = cmd + ["-std=c++23", "-Wall", "-Wextra", "-Werror"]
            probe = subprocess.run(
                flags + ["-x", "c++", "-fsyntax-only", "-"],
                input="#include <expected>\nstd::expected<int, int> value;\n",
                text=True, capture_output=True, timeout=30,
            )
            if probe.returncode == 0:
                cls.compiler = flags
                return
        raise unittest.SkipTest("C++23 compiler with std::expected unavailable")

    def run_cpp(self, cwd, *args):
        result = subprocess.run(self.compiler + list(args), cwd=cwd, capture_output=True,
                                text=True, timeout=60)
        self.assertEqual(result.returncode, 0, result.stdout + result.stderr)

    def test_sdk_and_backend(self):
        for tree in ("modules", "shared"):
            with self.subTest(tree=tree), tempfile.TemporaryDirectory() as tmp:
                self.compile_examples(Path(tmp), tree)

    def compile_examples(self, work, tree):
        for target in ("cpp-backend", "cpp-sdk"):
            materialize(work, target, tree)
        prefix = "modules/shared" if tree == "shared" else "modules"
        project = "demo/shared" if tree == "shared" else "demo"
        sdk = work / "cpp-sdk"
        backend = work / "cpp-backend"
        roots = {layer: "-I" + str(backend / prefix / "books" / layer / "include" / project)
                 for layer in ("domain", "application", "infrastructure", "presentation")}
        includes = ["-I" + str(sdk / prefix), "-I" + str(sdk / "include"), *roots.values()]

        # A backend controller can see only presentation and application interfaces.
        (work / "endpoint.cpp").write_text(
            '#include "books/presentation/endpoints/catalog_endpoint_controller.hpp"\n',
            encoding="utf-8",
        )
        self.run_cpp(work, roots["presentation"], roots["application"],
                     "-fsyntax-only", "endpoint.cpp")

        # Only the application interface is visible to the SDK surface implementation.
        public = install_headers(work, "cpp-sdk", SLOTS, {"api": sdk / prefix})
        for path in ("application/errors/sdk_application_failure.hpp",
                     "application/orchestration/load_resource_use_case.hpp"):
            dst = work / "private/books" / path
            dst.parent.mkdir(parents=True, exist_ok=True)
            shutil.copyfile(sdk / prefix / "books" / path, dst)
        source = sdk / prefix / "books/api/surfaces/resource_surface.cpp"
        self.run_cpp(work, "-I" + str(public), "-Iprivate", "-c", str(source), "-o", "surface.o")
        (work / "consumer.cpp").write_text(CONSUMER, encoding="utf-8")
        self.run_cpp(work, "-I" + str(public), "-c", "consumer.cpp", "-o", "consumer.o")
        (work / "core.cpp").write_text(CORE, encoding="utf-8")
        clock = backend / "modules/shared/clock/infrastructure/include/demo/shared"
        self.run_cpp(work, *includes, "-I" + str(clock), "-Icpp-sdk/modules/shared",
                     "-fno-exceptions", "-fsyntax-only", "core.cpp")
        (work / "main.cpp").write_text(MAIN, encoding="utf-8")
        self.run_cpp(work, *includes, "-Icpp-backend/src/bootstrap", "main.cpp", "consumer.o", "surface.o",
                     "cpp-sdk/src/composition/create_resource_surface.cpp", "-o", "check")
        subprocess.run([str(work / "check")], cwd=work, check=True, timeout=10)


CORE = r"""
#include "books/application/orchestration/archive_item.hpp"
#include "books/application/orchestration/load_resource.hpp"
#include "demo/kernel/kernel_types.hpp"
#include "transport/infrastructure/adapters/sdk_transport_config.hpp"
#include "clock/infrastructure/adapters/system_clock_facade.hpp"
"""

CONSUMER = r"""
#include "demo/sdk.hpp"
#include <cassert>
#include <type_traits>
#include <utility>

using namespace demo::sdk::books::api;

void check_sdk() {
    const demo::sdk::kernel::ResourceId id{"A"};
    assert(!id.empty() && id.view() == "A");
    static_assert(!std::is_copy_constructible_v<ResourceSurface>);
    auto sdk = create_resource_surface();
    assert(sdk);
    auto surface = std::move(*sdk);
    assert(sdk->get_resource("A").error().code == "internal");
    const auto found = surface.get_resource("A");
    assert(found && found->resource_id == "A" && found->active);
    assert(surface.get_resource("").error().code == "missing");
}
"""

MAIN = r"""
#include "app_wiring.hpp"
#include "books/infrastructure/adapters/json_payload_adapter.hpp"
#include <cassert>
#include <type_traits>

using namespace demo::books;
void check_sdk();

struct FakeDb final : infrastructure::persistence::ParameterizedDbClient {
    mutable bool archived = false;
    mutable int writes = 0;

    std::optional<bool> query_archived_state(std::string_view sql, std::string_view id,
                                             std::chrono::milliseconds limit) const override {
        assert(sql.contains("$1") && limit.count() > 0);
        if (id == "missing") return std::nullopt;
        if (id == "offline") throw 1;
        return archived;
    }

    bool archive_if_active(std::string_view sql, std::string_view id,
                           std::chrono::milliseconds limit) const override {
        assert(sql.contains("$1") && sql.contains("archived = FALSE") && limit.count() > 0);
        ++writes;
        if (id == "concurrent") return false;
        archived = true;
        return true;
    }
};

int main() {
    check_sdk();

    static_assert(!std::is_aggregate_v<domain::models::CatalogItem>);
    assert(!domain::models::CatalogItem::create(""));
    auto db = std::make_shared<FakeDb>();
    auto controller = demo::bootstrap::build_catalog_controller(db);
    assert(controller.handle_archive("").http_status == 400);
    assert(controller.handle_archive("missing").registry_error_code == "missing");
    assert(controller.handle_archive("offline").http_status == 503);
    assert(db->writes == 0);
    assert(controller.handle_archive("concurrent").http_status == 409);
    assert(controller.handle_archive("A").http_status == 204);
    assert(controller.handle_archive("A").registry_error_code == "conflict");
    assert(db->writes == 2);

    infrastructure::adapters::JsonPayloadAdapter codec;
    const auto parsed = codec.decode_id("{}", [](auto) { return std::string("A"); });
    assert(parsed && parsed->item_id == "A");
    assert(!codec.decode_id("{}", [](auto) -> std::string { throw 1; }));
}
"""


if __name__ == "__main__":
    unittest.main()
