"""Materialize and exercise the C SDK and backend examples offline in both module layouts."""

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
TARGETS = ("c-sdk", "c-backend")
SLOTS = {
    "project": "demo", "module": "books", "MODULE": "BOOKS", "c_prefix": "lib", "C_PREFIX": "LIB",
    "author": "Author", "reviewer": "Reviewer", "domain_expert": "Expert", "date": "19th-Dec-2026",
    "VALIDATION_ERROR_CODE": "invalid", "NOT_FOUND_ERROR_CODE": "missing",
    "CONFLICT_ERROR_CODE": "conflict", "UNAVAILABLE_ERROR_CODE": "offline",
    "INTERNAL_ERROR_CODE": "internal",
}


def render(text):
    return re.sub(r"\{([A-Za-z_]\w*)\}", lambda match: SLOTS[match[1]], text)


def materialize(tmp, name, tree):
    target = STACK / name
    base = target / "code-structures/c"
    for path in sorted(base.rglob("*.toml")):
        doc = tomllib.loads(path.read_text())
        meta = doc["metadata"]
        layer = meta["layer"]
        category = meta["category"]
        owner = None
        key = "shared_path" if tree == "shared" else "app_path"
        if layer == "composition_root":
            if category == "umbrella":
                continue
            category = layer
            if name == "c-backend":
                key = "bootstrap_dir"
            else:
                key = "factory_header" if meta["file_name"] == "sdk_factory.h" else "root"
        elif layer == "kernel":
            category, key = layer, "root"
        elif category == "dependency_owner":
            category, key = "infrastructure/adapters", "shared_path"
            owner = "transport" if name == "c-sdk" else "clock"
        elif path.is_relative_to(base / tree):
            category = layer + "/" + category
        else:
            continue
        layout = target / "folder-structures" / (category + ".toml")
        pattern = tomllib.loads(layout.read_text())["paths"][key]
        if owner:
            pattern = pattern.replace("{module}", owner)
        output = tmp / render(pattern)
        if key != "factory_header":
            output /= render(meta["file_name"])
        output.parent.mkdir(parents=True, exist_ok=True)
        with output.open("x") as stream:
            stream.write(render(doc["template"]["code"]))
        yield layer, output


def compiler():
    for option in ([os.environ["CC"]] if os.environ.get("CC") else ["cc", "clang", "gcc"]):
        cmd = shlex.split(option)
        if cmd and shutil.which(cmd[0]):
            return [*cmd, "-std=c17", "-Wall", "-Wextra", "-Werror"]
    raise unittest.SkipTest("C compiler unavailable")


class CExamples(unittest.TestCase):
    def test_shared_mirrors(self):
        for name in TARGETS:
            base = STACK / name / "code-structures/c"
            for path in (base / "modules").rglob("*.toml"):
                mirror = base / "shared" / path.relative_to(base / "modules")
                expected = path.read_text().replace("comment-structures/modules/",
                                                    "comment-structures/shared/")
                self.assertEqual(expected, mirror.read_text(), path)

    def test_c17(self):
        cc = compiler()
        for tree in ("modules", "shared"):
            with self.subTest(tree=tree), tempfile.TemporaryDirectory() as tmp:
                self.compile_examples(cc, Path(tmp), tree)

    def compile_examples(self, cc, tmp, tree):
        prefix = "modules/shared" if tree == "shared" else "modules"
        project = "demo/shared" if tree == "shared" else "demo"
        sdk = tmp / "c-sdk"
        backend = tmp / "c-backend"
        app = backend / prefix / "books"
        layers = ("domain", "application", "infrastructure", "presentation")
        roots = {layer: app / layer / "include" / project for layer in layers}
        sdk_root = sdk / prefix
        api = tmp / "api"
        allowed = {"domain": ["domain"], "application": ["application", "domain"],
                   "infrastructure": ["infrastructure", "domain"],
                   "presentation": ["presentation", "application"]}

        def build(includes, *args):
            flags = ["-I" + str(root) for root in includes]
            proc = subprocess.run([*cc, *flags, *args], cwd=tmp, text=True,
                                  capture_output=True, timeout=30)
            self.assertEqual(proc.returncode, 0, proc.stdout + proc.stderr)

        sdk_files = list(materialize(tmp, "c-sdk", tree))
        backend_files = list(materialize(tmp, "c-backend", tree))
        public = install_headers(tmp, "c-sdk", SLOTS, {"api": sdk_root})
        # Compile the implementation separately with only its application interfaces.
        for rel in ("api/surfaces/resource_surface_internal.h",
                    "application/orchestration/load_resource_use_case.h",
                    "application/errors/app_error.h"):
            path = api / "books" / rel
            path.parent.mkdir(parents=True, exist_ok=True)
            shutil.copyfile(sdk_root / "books" / rel, path)

        # Verify that every header compiles as the first include in a fresh translation unit.
        unit = tmp / "header.c"
        for layer, path in sdk_files + backend_files:
            if path.suffix != ".h":
                continue
            if path.is_relative_to(backend):
                includes = [roots[key] for key in allowed.get(layer, layers)]
            else:
                includes = [public, api] if layer == "api" else [public, sdk_root]
            unit.write_text(f'#include "{path}"\n')
            build(includes, "-fsyntax-only", unit)

        (tmp / "client.c").write_text(CLIENT)
        (tmp / "server.c").write_text(SERVER)
        build([public], "-c", "client.c", "-o", "client.o")
        build([public, api], "-c", sdk_root / "books/api/surfaces/resource_surface.c",
              "-o", "api.o")
        build([public, sdk_root], "-c", sdk / "src/composition/sdk.c", "-o", "sdk.o")
        build([*roots.values(), backend / "src/bootstrap"], "server.c", "client.o",
              "api.o", "sdk.o", "-o", "example")
        subprocess.run([tmp / "example"], check=True, cwd=tmp, timeout=10)


CLIENT = r"""
#include "demo/sdk.h"
#include <assert.h>
#include <string.h>

void check_sdk(void) {
    lib_sdk_t *sdk = NULL;
    lib_sdk_config_t bad = {.base_url = "https://invalid.example"};
    lib_sdk_config_t cfg = {.base_url = "memory://"};
    assert(lib_sdk_create(NULL, &sdk) == LIB_STATUS_INVALID_ARGUMENT);
    assert(lib_sdk_create(&bad, &sdk) == LIB_STATUS_UNAVAILABLE && sdk == NULL);
    assert(lib_sdk_create(&cfg, &sdk) == LIB_STATUS_OK && sdk != NULL);
    lib_resource_surface_t *surface = lib_sdk_resource_surface(sdk);
    char bytes[7] = "-------";
    lib_resource_view_t view = {bytes, 5, 17, false};
    lib_error_t error;
    assert(lib_resource_surface_get(NULL, "sample", 6, &view, NULL) == LIB_STATUS_INVALID_ARGUMENT);
    assert(lib_resource_surface_get(surface, "sample", 6, &view, &error)
           == LIB_STATUS_BUFFER_TOO_SMALL);
    assert(error.status == LIB_STATUS_BUFFER_TOO_SMALL && !strcmp(error.code, "invalid"));
    assert(lib_resource_surface_get(surface, "missing", 7, &view, &error) == LIB_STATUS_NOT_FOUND);
    assert(!strcmp(error.code, "missing") && !error.retryable);
    assert(view.id_len == 17 && !view.active && !memcmp(bytes, "-------", 7));
    view.id_cap = 6;
    assert(lib_resource_surface_get(surface, "sample", 6, &view, NULL) == LIB_STATUS_OK);
    assert(view.id_len == 6 && view.active && !memcmp(bytes, "sample-", 7));
    lib_sdk_destroy(sdk);
    lib_sdk_destroy(NULL);
}
"""

SERVER = r"""
#include "lib_app_wiring.h"
#include <assert.h>
#include <string.h>
void check_sdk(void);

typedef struct fake {
    char data[129];
    bool archived, fail_alloc;
    unsigned writes;
} fake_t;

static void *allocate(void *ctx, size_t len, size_t align) {
    fake_t *db = ctx;
    assert(align == _Alignof(char) && len <= sizeof(db->data));
    return db->fail_alloc ? NULL : db->data;
}

static lib_books_domain_status_t query(void *ctx, const char *sql, const char *param,
                                      size_t len, uint32_t timeout, bool *out) {
    fake_t *db = ctx;
    assert(strstr(sql, "$1") && timeout == 500 && len == 1);
    if (*param == 'n') return LIB_BOOKS_DOMAIN_NOT_FOUND;
    if (*param == 'x') return LIB_BOOKS_DOMAIN_UNAVAILABLE;
    *out = db->archived;
    return LIB_BOOKS_DOMAIN_OK;
}

static lib_books_domain_status_t update(void *ctx, const char *sql, const char *param,
                                       size_t len, uint32_t timeout, uint64_t *rows) {
    fake_t *db = ctx;
    assert(strstr(sql, "$1") && strstr(sql, "archived = FALSE") && timeout == 500);
    assert(len == 1 && param == db->data);
    ++db->writes;
    if (*param == 'w') return LIB_BOOKS_DOMAIN_UNAVAILABLE;
    *rows = *param == 'r' ? 0 : 1;
    db->archived = *rows == 1;
    return LIB_BOOKS_DOMAIN_OK;
}

static void expect(lib_wired_app_t *app, const char *id, int expected, const char *code) {
    lib_books_http_response_t resp;
    assert(lib_books_handle_archive(&app->endpoint, id, strlen(id), &resp) == 0);
    assert(resp.status_code == expected);
    if (code) assert(!strcmp(resp.registry_error_code, code));
    else assert(resp.registry_error_code == NULL);
}

int main(void) {
    check_sdk();
    fake_t db = {0};
    lib_arena_t arena = {&db, allocate};
    lib_books_db_vtable_t ops = {query, update};
    lib_server_config_t config = {"localhost", 8080, 0};
    lib_wired_app_t app;
    assert(lib_build_wired_app(&config, &ops, &db, &arena, &app) == LIB_BOOTSTRAP_INVALID_ARGUMENT);
    config.query_timeout_ms = 500;
    assert(lib_build_wired_app(&config, &ops, &db, &arena, &app) == LIB_BOOTSTRAP_OK);
    expect(&app, "", 400, "invalid");
    expect(&app, "n", 404, "missing");
    expect(&app, "x", 503, "offline");
    db.fail_alloc = true;
    expect(&app, "a", 503, "offline");
    db.fail_alloc = false;
    assert(db.writes == 0);
    expect(&app, "w", 503, "offline");
    expect(&app, "r", 409, "conflict");
    expect(&app, "a", 204, NULL);
    expect(&app, "a", 409, "conflict");
    assert(db.writes == 3);
}
"""


if __name__ == "__main__":
    unittest.main()
