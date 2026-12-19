"""Offline Goose compiler checks for SDK and backend templates. Never emit build sidecars."""

import os
from pathlib import Path
import re
import shutil
import subprocess
import tempfile
import tomllib
import unittest


STACK = Path(__file__).resolve().parents[2]
SLOTS = {
    "module": "books", "project": "demo", "c_prefix": "demo", "date": "19th-Dec-2026",
    "author": "Author", "reviewer": "Reviewer", "domain_expert": "Expert",
    "VALIDATION_ERROR_CODE": "invalid", "NOT_FOUND_ERROR_CODE": "missing",
    "CONFLICT_ERROR_CODE": "conflict", "UNAVAILABLE_ERROR_CODE": "offline",
    "INTERNAL_ERROR_CODE": "internal",
}


def render(text, module="books"):
    values = dict(SLOTS, module=module)
    return re.sub(r"\{([A-Za-z_]\w*)\}", lambda m: values[m[1]], text)


def materialize(tmp, target, tree):
    stack = STACK / target
    base = stack / "code-structures/goose"
    for path in sorted(base.rglob("*.toml")):
        doc = tomllib.loads(path.read_text())
        meta = doc["metadata"]
        layer = meta["layer"]
        if layer == "composition_root":
            category = layer
            key = "umbrella_entry" if target == "goose-sdk" else "main_file"
        elif layer == "kernel":
            category, key = layer, "root"
        elif meta["category"] == "dependency_owner":
            category, key = "dependency_owner", "shared_root"
        elif path.is_relative_to(base / tree):
            category = layer + "/" + meta["category"]
            key = "shared_path" if tree == "shared" else "app_path"
        else:
            continue
        layout = stack / "folder-structures" / (category + ".toml")
        pattern = tomllib.loads(layout.read_text())["paths"][key]
        if category == "dependency_owner":
            pattern = pattern.format(capability=meta["capability"], layer=meta["owner_layer"])
        output = tmp / render(pattern)
        if layer != "composition_root":
            output /= meta["file_name"]
        if output.suffix != ".goose" or not output.resolve().is_relative_to(tmp.resolve()):
            raise ValueError(output)
        if layer == "composition_root":
            entry = output
        module = "shared.books" if layer == "composition_root" and tree == "shared" else "books"
        output.parent.mkdir(parents=True, exist_ok=True)
        with output.open("x", encoding="utf-8") as stream:
            stream.write(render(doc["template"]["code"], module))
    return entry


def check(tmp, source):
    compiler = shutil.which(os.environ["GOOSE"]) if os.environ.get("GOOSE") else None
    if not compiler:
        raise unittest.SkipTest("Set GOOSE to the Goose language compiler")
    home = tmp / "home"
    home.mkdir(exist_ok=True)
    env = dict(HOME=str(home), TMPDIR=str(home), GOOSE_HOME=str(home / ".goose"), PATH=os.defpath)
    return subprocess.run([compiler, "check", "--offline", "--color", "never", source],
                          env=env, cwd=tmp, capture_output=True, text=True, timeout=30)


# Goose specializes reachable functions. A declaration-only root can hide errors in their bodies.
SDK = """
fn main() {
    let config = SdkConfig { timeout_ms: 1000, max_connections: 4, tls_verify_peer: true, wal_mode: true };
    let sdk, status = create_sdk(config);
    let surface = sdk_resource_surface(sdk);
    var bytes: u8[..64] = [65];
    let id = ResourceId { value: bytes, len: bytes.len };
    var view = ResourceView { id: bytes, id_len: 0, active: false };
    var err = SdkError { status: status, code: bytes, code_len: 0, retryable: false };
    let ok, code = resource_surface_get(surface, id, view, err);
    var output: u8[>..] = [];
    let exported = resource_surface_export_id(view, output);
    let adapter = HttpResourceGatewayAdapter { timeout_ms: 1000, max_connections: 4, tls_verify_peer: true };
    let query = ResourceFetchQuery { id: bytes, id_len: bytes.len, timeout_ms: 1000 };
    var entity = ResourceEntity { id: bytes, id_len: 0, active: false };
    var dom_err = make_gateway_error(ResourceErrorKind.none);
    let fetched, kind = adapter_fetch_resource(adapter, query, entity, dom_err);
    let app_err = AppResourceError { kind: AppErrorKind.none, registry_code: bytes, registry_code_len: 0, retryable: false };
    let retry = app_error_is_retryable(app_err);
}
"""
BACKEND = """
fn main() {
    let cfg = ServerBootstrapConfig { listen_port: 8080, query_timeout_ms: 1000, max_body_bytes: 128 };
    let graph, boot_err = assemble_wired_server(cfg, 1, 1);
    var bytes: u8[..64] = [65];
    let item, dom_err = create_domain_item(bytes[..]);
    let cmd = ArchiveItemCommand { item_id: bytes, item_id_len: bytes.len };
    let port = ItemRepositoryPort { repo_handle: 1, timeout_ms: 1000 };
    let uc = ArchiveUseCase { port: port, max_id_len: 64 };
    let result, app_err = execute_archive_use_case(uc, cmd, item);
    var output: u8[>..] = [];
    let response = handle_archive_request(graph.endpoint, 1, cmd, result, app_err, output);
    let snapshot = snapshot_from_item(item);
    let encoded = encode_outbound_snapshot(graph.codec, snapshot, output);
    let saved = pg_mark_item_archived(graph.pg_repo, bytes[..]);
    let mapped = port_error_to_domain(saved);
    let clock = SystemClockFacade { offset_ms: 0 };
    let ms, clock_status = system_clock_now_ms(clock);
}
"""


class GooseExamples(unittest.TestCase):
    def test_shared_mirrors(self):
        for target in ("goose-sdk", "goose-backend"):
            base = STACK / target / "code-structures/goose"
            for path in (base / "modules").rglob("*.toml"):
                mirror = base / "shared" / path.relative_to(base / "modules")
                expected = path.read_text().replace("comment-structures/modules/",
                                                    "comment-structures/shared/")
                expected = expected.replace("modules.{module}.", "modules.shared.{module}.")
                self.assertEqual(expected, mirror.read_text(), path)

    def test_native_owners(self):
        for target in ("goose-sdk", "goose-backend"):
            base = STACK / target / "code-structures/goose"
            for path in base.rglob("*.toml"):
                doc = tomllib.loads(path.read_text())
                meta = doc["metadata"]
                if re.search(r"(?m)^\s*extern fn ", doc["template"]["code"]):
                    self.assertEqual(meta["category"], "dependency_owner", path)
                    self.assertIn(meta["owner_layer"], {"infrastructure", "presentation"})
                if "build_sidecar" in doc:
                    self.assertEqual(meta["layer"], "composition_root", path)
                    sidecar = doc["build_sidecar"]
                    self.assertEqual(Path(meta["file_name"]).with_suffix(".build").name,
                                     sidecar["filename"])
                    self.assertNotIn("link_libs", sidecar["content"])

    def test_check_offline(self):
        for target, client in (("goose-sdk", SDK), ("goose-backend", BACKEND)):
            for tree in ("modules", "shared"):
                with self.subTest(target=target, tree=tree), tempfile.TemporaryDirectory() as d:
                    tmp = Path(d)
                    root = materialize(tmp, target, tree)
                    exercise = root.with_name("exercise.goose")
                    exercise.write_text(root.read_text() + client)
                    self.assertFalse(list(tmp.rglob("*.build")))
                    for path in (root, exercise):
                        result = check(tmp, path)
                        self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
                        self.assertNotIn("warning:", result.stdout + result.stderr)


if __name__ == "__main__":
    unittest.main()
