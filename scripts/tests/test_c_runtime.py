"""Compile and exercise both rendered C runtime template trees without a shared prelude."""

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


TARGET = Path(__file__).resolve().parents[2] / "c-runtime"
CODE = TARGET / "code-structures/c"
SLOTS = {"c_prefix": "demo", "C_PREFIX": "DEMO", "project": "sample", "module": "loans"}
FLAGS = ["-std=c17", "-Wall", "-Wextra", "-Werror", "-pedantic"]
PUBLIC = r"""
#include "sample/runtime.h"
#include <assert.h>

/* A host may already use the SDK's application error type. */
typedef struct demo_app_error_s demo_app_error_t;

void exercise_public_api(demo_loan_facade_t facade) {
    const char id[] = {'a', '\0', 'b'};
    demo_close_loan_input_t input = {id, sizeof id, true};
    demo_close_loan_output_t out = {NULL, 0, true};
    assert(demo_loan_facade_close(NULL, &input, &out) == DEMO_RUNTIME_APP_ERROR_INVALID_ARGUMENT);
    assert(demo_loan_facade_close(&facade, NULL, &out) == DEMO_RUNTIME_APP_ERROR_INVALID_ARGUMENT);
    assert(demo_loan_facade_close(&facade, &input, NULL) == DEMO_RUNTIME_APP_ERROR_INVALID_ARGUMENT);
    demo_close_loan_input_t invalid = {NULL, 3, true};
    assert(demo_loan_facade_close(&facade, &invalid, &out) == DEMO_RUNTIME_APP_ERROR_INVALID_ARGUMENT);
    demo_close_loan_input_t other = {"a\0x", 3, true};
    assert(demo_loan_facade_close(&facade, &other, &out) == DEMO_RUNTIME_APP_ERROR_LOAN_NOT_FOUND);
    input.active = false;
    assert(demo_loan_facade_close(&facade, &input, &out) == DEMO_RUNTIME_APP_ERROR_LOAN_ALREADY_CLOSED);
    assert(out.loan_id_ptr == NULL && out.loan_id_len == 0 && out.active);
    input.active = true;
    assert(demo_loan_facade_close(&facade, &input, &out) == DEMO_RUNTIME_APP_ERROR_NONE);
    assert(out.loan_id_ptr == id && out.loan_id_len == sizeof id && !out.active);
    out.active = true;
    assert(demo_loan_facade_close(&facade, &input, &out) == DEMO_RUNTIME_APP_ERROR_LOAN_ALREADY_CLOSED);
    assert(out.active);
}
"""
HOST = r"""
#include "demo_runtime_wiring.h"
#include <assert.h>

void exercise_public_api(demo_loan_facade_t facade);

int main(void) {
    const char id[] = {'a', '\0', 'b'};
    demo_runtime_context_t first, second;
    demo_loan_facade_t facade = {0};
    demo_close_loan_input_t input = {id, sizeof id, true};
    demo_close_loan_output_t out = {0};
    assert(demo_build_runtime_facade(&first, id, 0, &facade) == DEMO_RUNTIME_APP_ERROR_INVALID_ARGUMENT);
    assert(demo_loan_facade_close(&facade, &input, &out) == DEMO_RUNTIME_APP_ERROR_INVALID_ARGUMENT);

    assert(demo_build_runtime_facade(&first, id, sizeof id, &facade) == DEMO_RUNTIME_APP_ERROR_NONE);
    const demo_loan_store_vtable_t *valid = first.port.vtable;
    const demo_loan_store_vtable_t broken = {0};
    first.port.vtable = &broken;
    assert(demo_loan_facade_close(&facade, &input, &out) == DEMO_RUNTIME_APP_ERROR_INVALID_ARGUMENT);
    first.port.vtable = valid;
    exercise_public_api(facade);
    assert(first.memory.writes_recorded == 1 && !first.memory.state.active);
    assert(first.memory.state.loan_id.ptr == id);

    assert(demo_build_runtime_facade(&second, id, sizeof id, &facade) == DEMO_RUNTIME_APP_ERROR_NONE);
    exercise_public_api(facade);
    assert(second.memory.writes_recorded == 1 && first.memory.writes_recorded == 1);
    return 0;
}
"""


def render(text):
    for key, value in SLOTS.items():
        text = text.replace("{" + key + "}", value)
    return text


def header(source, directory):
    doc = tomllib.loads(source.read_text(encoding="utf-8"))
    path = directory / render(doc["metadata"]["file_name"])
    path.parent.mkdir(parents=True, exist_ok=True)
    with path.open("x", encoding="utf-8") as stream:
        stream.write(render(doc["template"]["code"]))
    return path


class CRuntimeExamples(unittest.TestCase):
    def test_mirrors(self):
        for kind in ("code-structures/c", "comment-structures"):
            base = TARGET / kind
            for path in (base / "modules/_template").rglob("*.toml"):
                mirror = base / "shared" / path.relative_to(base / "modules")
                expected = path.read_text().replace("comment-structures/modules/",
                                                    "comment-structures/shared/")
                self.assertEqual(expected, mirror.read_text(), path)

    def test_lifecycle(self):
        candidates = [os.environ["CC"]] if os.environ.get("CC") else ["clang", "cc", "gcc"]
        for candidate in candidates:
            compiler = shlex.split(candidate)
            if not compiler or not shutil.which(compiler[0]):
                continue
            probe = subprocess.run([*compiler, *FLAGS, "-x", "c", "-fsyntax-only", "-"],
                                   input="#include <stdbool.h>\nbool ok = true;\n", text=True,
                                   capture_output=True, timeout=30)
            if probe.returncode == 0:
                break
        else:
            self.skipTest("A C17 compiler supporting strict warnings is required")

        for tree in ("modules", "shared"):
            with self.subTest(tree=tree), tempfile.TemporaryDirectory() as temp:
                self.compile_examples(Path(temp), tree, compiler)

    def compile_examples(self, tmp, tree, compiler):
        base = CODE / tree / "_template"
        key = "shared_path" if tree == "shared" else "app_path"
        headers = []
        includes = {}
        for source in sorted(base.glob("*/*/*.toml")):
            layer, category, _ = source.relative_to(base).parts
            layout = TARGET / "folder-structures" / layer / (category + ".toml")
            directory = tmp / render(tomllib.loads(layout.read_text())["paths"][key])
            headers.append((layer, header(source, directory)))
            includes[layer] = directory.parent if layer == "infrastructure" else directory.parents[2]
        clock = header(CODE / "shared/_template/dependency_owner/owner_library.toml",
                       tmp / "c-runtime/modules/shared/clock/infrastructure/src/adapters")
        headers.append(("infrastructure", clock))
        wiring = header(CODE / "composition_root/wiring.toml", tmp / "c-runtime/src/wiring")
        includes["wiring"] = wiring.parent

        def compile_with(layers, *args):
            paths = [f"-I{includes[layer]}" for layer in layers]
            subprocess.run([*compiler, *FLAGS, *paths, *args], cwd=tmp, check=True, timeout=30)

        allowed = {"domain": ["domain"], "application": ["application", "domain"],
                   "infrastructure": ["infrastructure", "domain"],
                   "presentation": ["presentation", "application"]}
        for layer, path in headers:
            # Check first-include safety and deterministic guards with no injected declarations.
            (tmp / "include.c").write_text(f'#include "{path}"\n' * 2)
            compile_with(allowed[layer], "-ffreestanding", "-fsyntax-only", "include.c")
        (tmp / "public.c").write_text(PUBLIC)
        (tmp / "host.c").write_text(HOST)
        includes["installed"] = install_headers(
            tmp, "c-runtime", SLOTS, {layer: includes[layer] for layer in allowed["presentation"]})
        compile_with(["installed"], "-c", "public.c", "-o", "public.o")
        compile_with([*allowed, "wiring"], "host.c", "public.o", "-o", "client")
        subprocess.run([tmp / "client"], cwd=tmp, check=True, timeout=10)


if __name__ == "__main__":
    unittest.main()
