"""Static worker dependency checks in disposable Git fixtures."""

import os
from pathlib import Path
import subprocess
import sys
import tempfile
import tomllib
import unittest


STACK = Path(__file__).resolve().parents[2]
GATE = STACK / "repo-scripts/check_boundaries.sh"
PACKAGE = "workers/relay/src/relay/"


class WorkerBoundaries(unittest.TestCase):
    def setUp(self):
        temp = tempfile.TemporaryDirectory()
        self.addCleanup(temp.cleanup)
        self.repo = Path(temp.name) / "consumer"
        self.repo.mkdir()
        self.env = dict(PATH=temp.name + os.pathsep + os.environ["PATH"], HOME=temp.name,
                        HACHI_STACK_ROOT=str(STACK), PYTHONPATH=temp.name, PYTHON=sys.executable)
        self.calls = Path(temp.name) / "calls"
        wrapper = Path(temp.name) / "python3"
        wrapper.write_text('#!/bin/sh\necho "$1 $2 $3" >> "$HOME/calls"\nexec "$PYTHON" "$@"\n')
        wrapper.chmod(0o755)
        (Path(temp.name) / "ast.py").write_text("raise RuntimeError('loaded PYTHONPATH')\n")
        self.git("init", "-q")

    def git(self, *args):
        subprocess.run(["git", *args], cwd=self.repo, env=self.env, check=True)

    def write(self, path, text):
        dest = self.repo / path
        dest.parent.mkdir(parents=True, exist_ok=True)
        dest.write_text(text, encoding="utf-8")

    def check(self, *errors, calls=1, status=None):
        result = subprocess.run(["bash", str(GATE)], cwd=self.repo, env=self.env, text=True,
                                stdout=subprocess.PIPE, stderr=subprocess.STDOUT, timeout=60)
        self.assertEqual(result.returncode, int(bool(errors)) if status is None else status,
                         result.stdout)
        if status is None:
            self.assertEqual(result.stdout.count("VIOLATION:"), len(errors), result.stdout)
        for error in errors:
            self.assertIn(error, result.stdout)
        invocations = self.calls.read_text().splitlines() if self.calls.exists() else []
        self.assertEqual(invocations, ["-I -S -B"] * calls)

    def test_absolute_relative_aliased_and_nested_layer_edges(self):
        self.write(PACKAGE + "application/services/task one.py",
                   "import os, relay.api.routes as wire\n"
                   "if False:\n    from ... import (constants, infrastructure as outside)\n"
                   "from .. import api  # relay.application.api, not relay.api\n"
                   "from other.infrastructure import something\n")
        self.write(PACKAGE + "api/dependencies.py",
                   "def bind():\n    from ..infrastructure.http import (Client, Settings)\n")
        self.write(PACKAGE + "infrastructure/__init__.py", "from relay import api as resources\n")
        self.write(PACKAGE + "observability/log.py", "from relay.api import *\n")
        self.write(PACKAGE + "constants/keys.py", "from .. import api\n")
        self.write("workers/second/src/second/api/routes/main.py", "import second.infrastructure\n")
        self.git("add", ".")
        edge = "forbidden Python worker layer edge"
        self.check(f"task one.py:1: {edge} application -> api",
                   f"task one.py:3: {edge} application -> infrastructure",
                   f"dependencies.py:2: {edge} api -> infrastructure",
                   f"__init__.py:1: {edge} infrastructure -> api",
                   f"log.py:1: {edge} observability -> api",
                   f"keys.py:1: {edge} constants -> api",
                   f"main.py:1: {edge} api -> infrastructure")

    def test_external_import_owners(self):
        cases = {
            "application/services/task.py": ["fastapi", "starlette", "uvicorn", "httpx", "pydantic"],
            "infrastructure/http/other.py": ["httpx", "anyio", "httpcore"],
            "infrastructure/config/other.py": ["pydantic", "pydantic_settings"],
            "infrastructure/speech/client.py": ["requests", "idna"],
            "api/routes/work.py": ["starlette", "httpx"],
            "api/schemas/body.py": ["fastapi"],
        }
        errors = []
        for path, imports in cases.items():
            self.write(PACKAGE + path, "".join(
                f"from {name}.sub import value as alias\n" for name in imports))
            for line, name in enumerate(imports, 1):
                errors.append(f"{path}:{line}: forbidden Python worker import {name} (")
        self.git("add", ".")
        self.check(*errors)

    def test_allowed_imports_and_non_execution(self):
        self.write(PACKAGE + "main.py", "import relay.api, relay.application, relay.infrastructure\n")
        self.write(PACKAGE + "application/services/task.py",
                   "from ... import constants, observability\n"
                   "from ..ports import infrastructure\n"
                   "import relay.application.api, httpx_helper\n"
                   "# from relay.api import route\ntext = 'import httpx'\n"
                   "raise RuntimeError('worker was executed')\n")
        self.write(PACKAGE + "infrastructure/http/http_client.py", "import httpx, anyio\n")
        self.write(PACKAGE + "api/dependencies.py", "from starlette.requests import ClientDisconnect\n")
        self.git("add", ".")
        self.write(PACKAGE + "application/untracked.py", "import httpx\n")
        self.check()

    def test_only_tests_or_untracked_sources_need_no_interpreter(self):
        self.write("workers/relay/tests/test_http.py", "import httpx, httpcore\n")
        self.write("workers/relay/scripts/run.py", "import uvicorn\n")
        self.git("add", ".")
        self.write(PACKAGE + "application/not_added.py", "import fastapi\n")
        self.check(calls=0)

    def test_deleted_tracked_source_is_reported_before_starting_python(self):
        path = PACKAGE + "application/task.py"
        self.write(path, "import os\n")
        self.git("add", ".")
        (self.repo / path).unlink()
        self.check(f"cannot read tracked file '{path}'", calls=0)

    def test_invalid_source_fails_closed(self):
        self.write(PACKAGE + "application/task.py", "from (\n")
        self.git("add", ".")
        self.check("task.py:1: cannot parse Python worker source")

    def test_symlink_is_refused_before_starting_python(self):
        self.write(PACKAGE + "application/task.py", "import os\n")
        self.git("add", ".")
        task = self.repo / PACKAGE / "application/task.py"
        task.unlink()
        task.symlink_to(self.repo.parent / "ast.py")
        self.check("refusing symbolic link", calls=0, status=2)

    def test_shipped_worker_modules(self):
        templates = STACK / "python-worker/code-structures/python/modules/_template"
        tool_stems = {"tool_constants": "constants/tools", "ocr_constants": "ocr/constants"}
        for path in templates.rglob("*.toml"):
            data = tomllib.loads(path.read_text())
            for key, code in data["examples"].items():
                if path.stem == "tools":
                    stem = key.removesuffix("_example")
                    suffix = "/" + tool_stems.get(stem, stem) + ".py"
                    target = next(p for p in data["paths"]["app_paths"] if p.endswith(suffix))
                else:
                    name = data["files"]["main_file"] if key == "output_example" else key + ".py"
                    target = data["paths"]["app_path"] + "/" + name
                self.write(target.replace("{worker_package}", "relay"),
                           code.replace("{worker_package}", "relay"))
        self.git("add", ".")
        self.check()
