"""Compile the runtime template examples with only the permitted layer include paths."""

import os
from pathlib import Path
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


ROOT = Path(__file__).resolve().parents[2] / "cpp-runtime"
CODE = ROOT / "code-structures/cpp"
FLAGS = ["-std=c++23", "-Wall", "-Wextra", "-Werror", "-fno-exceptions", "-fno-rtti"]
SLOTS = {
    "project": "demo", "module": "loans", "date": "19th-Dec-2026",
    "author": "Author", "reviewer": "Reviewer", "domain_expert": "Expert",
    "NOT_FOUND_ERROR_CODE": "missing", "CONFLICT_ERROR_CODE": "conflict",
    "UNAVAILABLE_ERROR_CODE": "unavailable", "INTERNAL_ERROR_CODE": "internal",
}
CLIENT = r"""
#include "demo/runtime.hpp"

#include <cassert>
#include <type_traits>
#include <utility>

using namespace demo::runtime::loans;
using application::RuntimeAppError;
using presentation::build_runtime_facade;
static_assert(std::is_same_v<decltype(build_runtime_facade("a")), presentation::RuntimeLoanFacade>);

int main() {
    auto facade = build_runtime_facade("a");
    const auto missing = facade.close_loan("b");
    assert(!missing && missing.error() == RuntimeAppError::LoanNotFound);
    assert(application::error_code(missing.error()) == "missing");
    const auto result = facade.close_loan("a");
    static_assert(std::is_same_v<decltype(result)::value_type, application::RuntimeLoanView>);
    assert(result && result->loan_id == "a" && !result->active);
    auto moved = std::move(facade);
    const auto repeated = moved.close_loan("a");
    assert(!repeated && repeated.error() == RuntimeAppError::LoanAlreadyClosed);
    assert(application::error_code(repeated.error()) == "conflict");
    const auto empty = facade.close_loan("a");
    assert(!empty && empty.error() == RuntimeAppError::Unavailable);
    assert(application::error_code(empty.error()) == "unavailable");
    auto other = build_runtime_facade("a");
    assert(other.close_loan("a").has_value());
}
"""


def compiler():
    candidates = ([shlex.split(os.environ["CXX"])] if os.environ.get("CXX")
                  else [["clang++"], ["g++"], ["c++"]])
    for command in candidates:
        if not command or not shutil.which(command[0]):
            continue
        probe = subprocess.run(
            [*command, *FLAGS, "-x", "c++", "-fsyntax-only", "-"],
            input="#include <expected>\nstd::expected<int, int> result{1};\n",
            text=True, capture_output=True, timeout=30,
        )
        if probe.returncode == 0:
            return [*command, *FLAGS]
    raise unittest.SkipTest("Requires C++23 std::expected with exceptions and RTTI disabled")


def render(template, directory):
    doc = tomllib.loads(template.read_text(encoding="utf-8"))
    path = directory / doc["metadata"]["file_name"]
    path.parent.mkdir(parents=True, exist_ok=True)
    body = doc["template"]["code"]
    for key, value in SLOTS.items():
        body = body.replace("{" + key + "}", value)
    with path.open("x", encoding="utf-8") as stream:
        stream.write(body)
    return path


class RuntimeExamples(unittest.TestCase):
    def test_shared_mirror(self):
        for source in (CODE / "modules/_template").rglob("*.toml"):
            mirror = CODE / "shared" / source.relative_to(CODE / "modules")
            expected = source.read_text().replace("comment-structures/modules/",
                                                  "comment-structures/shared/")
            self.assertEqual(expected, mirror.read_text(), source)

    def test_lifecycle(self):
        cxx = compiler()
        for tree in ("modules", "shared"):
            with self.subTest(tree=tree), tempfile.TemporaryDirectory() as tmp:
                self.compile_runtime(Path(tmp), tree, cxx)

    def compile_runtime(self, tmp, tree, cxx):
        base = CODE / tree / "_template"
        prefix = "modules/shared" if tree == "shared" else "modules"
        project = "demo/shared" if tree == "shared" else "demo"
        module = tmp / "cpp-runtime" / prefix / "loans"
        includes = {
            layer: module / layer / "include" / project
            for layer in ("domain", "application", "presentation")
        }
        includes["infrastructure"] = module / "infrastructure/src"
        headers = []
        for source in sorted(base.glob("*/*/*.toml")):
            layer, category, _ = source.relative_to(base).parts
            layout = ROOT / "folder-structures" / layer / (category + ".toml")
            key = "shared_path" if tree == "shared" else "app_path"
            path = tomllib.loads(layout.read_text())["paths"][key]
            dest = tmp / path.replace("{module}", "loans").replace("{project}", "demo")
            headers.append((layer, render(source, dest)))
        clock = render(CODE / "shared/_template/dependency_owner/owner_library.toml",
                       tmp / "cpp-runtime/modules/shared/clock/infrastructure/src/adapters")
        headers.append(("infrastructure", clock))
        wiring = render(CODE / "composition_root/wiring.toml", tmp / "cpp-runtime/src/wiring")

        def compile_with(layers, *args):
            paths = [f"-I{includes[layer]}" for layer in layers]
            subprocess.run([*cxx, *paths, *args], check=True, cwd=tmp, timeout=45)

        # Each header must work as the first include in a fresh translation unit.
        allowed = {"domain": ["domain"], "application": ["application", "domain"],
                   "infrastructure": ["infrastructure", "domain"],
                   "presentation": ["presentation", "application"]}
        for index, (layer, header) in enumerate(headers):
            unit = tmp / f"header_{index}.cpp"
            unit.write_text(f'#include "{header}"\n')
            compile_with(allowed[layer], "-fsyntax-only", unit)
        compile_with(includes, "-c", wiring, "-o", "wiring.o")
        (tmp / "consumer.cpp").write_text(CLIENT, encoding="utf-8")
        includes["installed"] = install_headers(
            tmp, "cpp-runtime", SLOTS, {layer: includes[layer] for layer in allowed["presentation"]})
        compile_with(["installed"], "consumer.cpp", "wiring.o", "-o", "consumer")
        subprocess.run([tmp / "consumer"], cwd=tmp, check=True, timeout=10)


if __name__ == "__main__":
    unittest.main()
