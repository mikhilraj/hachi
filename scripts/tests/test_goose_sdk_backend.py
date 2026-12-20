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
            if target == "goose-sdk":
                key = "umbrella_entry"
            else:
                key = "bootstrap_dir" if meta["category"] == "wiring" else "main_file"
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
        if layer != "composition_root" or key == "bootstrap_dir":
            output /= meta["file_name"]
        if output.suffix != ".goose" or not output.resolve().is_relative_to(tmp.resolve()):
            raise ValueError(output)
        if layer == "composition_root" and key != "bootstrap_dir":
            entry = output
        module = "shared.books" if layer == "composition_root" and tree == "shared" else "books"
        output.parent.mkdir(parents=True, exist_ok=True)
        with output.open("x", encoding="utf-8") as stream:
            stream.write(render(doc["template"]["code"], module))
    return entry


def check(tmp, source, *, run_pure=False):
    compiler = shutil.which(os.environ["GOOSE"]) if os.environ.get("GOOSE") else None
    if not compiler:
        raise unittest.SkipTest("Set GOOSE to the Goose language compiler")
    home = tmp / "home"
    home.mkdir(exist_ok=True)
    env = dict(HOME=str(home), TMPDIR=str(home), GOOSE_HOME=str(home / ".goose"), PATH=os.defpath)
    command = ["run", "--debug"] if run_pure else ["check"]
    return subprocess.run([compiler, *command, "--offline", "--color", "never", source],
                          env=env, cwd=tmp, capture_output=True, text=True, timeout=30)


# Goose specializes reachable functions. A declaration-only root can hide errors in their bodies.
SDK = """
fn main() {
    let cfg = SdkConfig { timeout_ms: 100, max_connections: 1, tls_verify_peer: true, wal_mode: true };
    let sdk, status = create_sdk(cfg);
    assert(status == SdkStatus.ok);
    let surface = sdk_resource_surface(sdk);
    var view = ResourceView { id: [], id_len: 0, active: false };
    var err = SdkError { status: status, code: [], code_len: 0, retryable: false };
    var key: u8 = 'A';
    while key <= 'G' {
        let id = ResourceId { value: [key, 88], len: 1 };
        let ok, result = resource_surface_get(surface, id, view, err);
        if key <= 'B' {
            assert(ok && result == SdkStatus.ok);
            if key == 'A' { assert(view.active); } else { assert(!view.active); }
            assert(view.id_len == 1 && view.id[0] == key);
        } else {
            assert(!ok && err.status == result);
            assert(view.id_len == 1 && view.id[0] == 'B' && !view.active);
            if key == 'E' {
                assert(result == SdkStatus.not_found && !err.retryable && err.code[..] == "missing");
            } else if key == 'F' {
                assert(result == SdkStatus.conflict && !err.retryable && err.code[..] == "conflict");
            } else {
                assert(result == SdkStatus.unavailable && err.retryable && err.code[..] == "offline");
            }
        }
        key = key + 1;
    }
    var output: u8[>..] = [];
    assert(resource_surface_export_id(view, output) == SdkStatus.ok && output[..] == "B");
    let app_err = AppResourceError {
        kind: AppErrorKind.none, registry_code: [], registry_code_len: 0, retryable: false,
    };
    assert(!app_error_is_retryable(app_err));
}
"""
BACKEND = """
fn main() {
    let cfg = ServerBootstrapConfig { listen_port: 8080, query_timeout_ms: 100, max_body_bytes: 32 };
    let graph, boot = assemble_wired_server(cfg, 42, 1);
    assert(boot == BootstrapError.Ok);
    var key: u8 = 'A';
    while key <= 'F' {
        let cmd = ArchiveItemCommand { item_id: [key], item_id_len: 1 };
        let frame, err = dispatch_archive(graph, key, 10, cmd);
        assert(frame.body_len > 0);
        if key == 'A' { assert(frame.status_code == 200 && err == DispatchError.Ok); }
        if key == 'B' { assert(frame.status_code == 404 && err == DispatchError.Ok); }
        if key == 'C' { assert(frame.status_code == 503 && err == DispatchError.Ok); }
        if key == 'D' { assert(frame.status_code == 500 && err == DispatchError.EncodeFailed); }
        if key == 'E' { assert(frame.status_code == 200 && err == DispatchError.SendFailed); }
        if key == 'F' { assert(frame.status_code == 500 && err == DispatchError.EncodeFailed); }
        key = key + 1;
    }
    let item, domain_err = create_domain_item("A");
    assert(domain_err == DomainError.Ok);
    var output: u8[>..] = [];
    let encoded = encode_outbound_snapshot(graph.codec, snapshot_from_item(item), output);
    assert(encoded == CodecError.Ok && output[..] == "{}");
    let clock = SystemClockFacade { offset_ms: 1 };
    let ms, clock_status = system_clock_now_ms(clock);
    assert(clock_status == ClockStatus.Ok && ms == 100);
}
"""


def exercise(root, client):
    source = root.with_name("exercise.goose")
    module = "src.bootstrap.wiring" if root.stem == "main" else root.stem
    source.write_text(f"import {module};\n" + client)
    return source


# Only import the portable facade or application and inject deterministic domain operations.
PURE_SDK = """
import modules.{module}.api.surfaces.surface;

fn fake_fetch(query: const ResourceFetchQuery&, out: ResourceEntity&) -> ResourceErrorKind {
    assert(query.timeout_ms == 100 && query.id_len == 1 && query.id.len == 1);
    if query.id[0] == 66 {
        return ResourceErrorKind.not_found;
    }
    if query.id[0] == 67 {
        out.id = [];
        out.id_len = 1;
        return ResourceErrorKind.none;
    }
    assert(query.id[0] == 65);
    out.id = query.id;
    out.id_len = query.id_len;
    out.active = false;
    return ResourceErrorKind.none;
}

fn main() {
    let gateway = ResourceGatewayPort { endpoint_id: 1, default_timeout_ms: 100 };
    let loader = LoadResourceUseCase { gateway: gateway, max_retries: 0 };
    let surface = ResourceSurface { load_resource: loader };
    var view = ResourceView { id: [88], id_len: 1, active: true };
    var err = SdkError { status: SdkStatus.ok, code: [], code_len: 0, retryable: false };
    var output: u8[>..] = [];
    var n: i64 = -1;
    while n <= 65 {
        if n != 1 {
            let bad = ResourceId { value: [65], len: n };
            let ok, status = resource_surface_get_with(surface, bad, view, err, fake_fetch);
            assert(!ok && status == SdkStatus.invalid_argument && view.id[0] == 88);
            assert(err.code_len == 7 && err.code[..] == "invalid" && !err.retryable);
            let malformed = ResourceView { id: [65], id_len: n, active: true };
            assert(resource_surface_export_id(malformed, output) == SdkStatus.invalid_argument);
            assert(output.len == 0);
        }
        n = n + 1;
    }
    let missing = ResourceId { value: [66], len: 1 };
    let absent, failure = resource_surface_get_with(surface, missing, view, err, fake_fetch);
    assert(!absent && failure == SdkStatus.not_found && view.id[0] == 88);
    assert(err.code_len == 7 && err.code[..] == "missing");
    let corrupt = ResourceId { value: [67], len: 1 };
    let accepted, bad_data = resource_surface_get_with(surface, corrupt, view, err, fake_fetch);
    assert(!accepted && bad_data == SdkStatus.unavailable && err.retryable && view.id[0] == 88);
    let valid = ResourceId { value: [65, 88], len: 1 };
    let found, status = resource_surface_get_with(surface, valid, view, err, fake_fetch);
    assert(found && status == SdkStatus.ok && !view.active);
    assert(resource_surface_export_id(view, output) == SdkStatus.ok);
    assert(output.len == 1 && output[0] == 65);
}
"""

PURE_BACKEND = """
import modules.{module}.application.orchestration.archive_use_case;

fn fake_save(port: ItemRepositoryPort, id: const u8[:]) -> PortError {
    assert(port.repo_handle == 42 && port.timeout_ms == 100);
    assert(id.len == 1);
    if id[0] == 66 { return PortError.NotFound; }
    if id[0] == 67 { return PortError.Timeout; }
    assert(id[0] == 65);
    return PortError.Ok;
}

fn main() {
    let repo = ItemRepositoryPort { repo_handle: 42, timeout_ms: 100 };
    let uc = ArchiveUseCase { port: repo, max_id_len: 64 };
    var n: i64 = -1;
    while n <= 65 {
        if n != 1 {
            let bad = ArchiveItemCommand { item_id: [88], item_id_len: n };
            let empty, invalid = execute_archive_use_case(uc, bad, fake_save);
            assert(invalid == AppError.ValidationFailed && !empty.archived);
        }
        n = n + 1;
    }
    let missing = ArchiveItemCommand { item_id: [66], item_id_len: 1 };
    let absent, miss = execute_archive_use_case(uc, missing, fake_save);
    assert(miss == AppError.NotFound && !absent.archived);
    let timeout = ArchiveItemCommand { item_id: [67], item_id_len: 1 };
    let failed, unavailable = execute_archive_use_case(uc, timeout, fake_save);
    assert(unavailable == AppError.Unavailable && !failed.archived);
    let valid = ArchiveItemCommand { item_id: [65, 88], item_id_len: 1 };
    let archived, ok = execute_archive_use_case(uc, valid, fake_save);
    assert(ok == AppError.Ok && archived.archived);
    assert(archived.item_id.len == 1 && archived.item_id[0] == 65);
}
"""


class GooseExamples(unittest.TestCase):
    def test_pure_ports_offline(self):
        for target, client in (("goose-sdk", PURE_SDK), ("goose-backend", PURE_BACKEND)):
            for tree in ("modules", "shared"):
                with self.subTest(target=target, tree=tree), tempfile.TemporaryDirectory() as d:
                    tmp = Path(d)
                    root = materialize(tmp, target, tree)
                    source = root.with_name("pure_test.goose")
                    module = "shared.books" if tree == "shared" else "books"
                    source.write_text(client.replace("{module}", module))
                    self.assertFalse(list(tmp.rglob("*.build")))
                    result = check(tmp, source, run_pure=True)
                    self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
                    self.assertNotIn("warning:", result.stdout + result.stderr)

    def test_composed_sdk_transport_offline(self):
        for tree in ("modules", "shared"):
            with self.subTest(tree=tree), tempfile.TemporaryDirectory() as d:
                tmp = Path(d)
                root = materialize(tmp, "goose-sdk", tree)
                # Keep the owner's declaration and replace only the native operation's body.
                owner = root.parent / "modules/shared/transport/infrastructure/owner_module.goose"
                code = owner.read_text().replace("extern fn c_http_fetch_resource(",
                                                 "fn c_http_fetch_resource(")
                binding = ' = "demo_http_fetch_resource_state";'
                self.assertIn(binding, code)
                owner.write_text(code.replace(binding, """ {
    assert(timeout_ms == 100 && resource_id.len == 1);
    if resource_id[0] == 65 { out_active = 1; return 0; }
    if resource_id[0] == 66 { out_active = 0; return 0; }
    if resource_id[0] == 67 { return 0; }
    if resource_id[0] == 68 { out_active = 2; return 0; }
    if resource_id[0] == 69 { return 1; }
    if resource_id[0] == 70 { return 2; }
    out_active = 1;
    return -1;
}"""))
                source = exercise(root, SDK)
                self.assertFalse(list(tmp.rglob("*.build")))
                result = check(tmp, source, run_pure=True)
                self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
                self.assertNotIn("warning:", result.stdout + result.stderr)

    def test_dispatch_offline(self):
        # Keep the actual endpoint. Replace just its native owners with deterministic Goose doubles.
        with tempfile.TemporaryDirectory() as d:
            tmp = Path(d)
            root = materialize(tmp, "goose-backend", "modules")
            shared = root.parent / "modules/shared"
            (shared / "web/presentation/web_owner.goose").write_text("""
fn h2o_next_archive(host: u64, handle: u64&, body_len: i64&, id: u8[>..]&) -> i32 {
    handle = host;
    body_len = 100;
    var i: i64 = 0;
    while i < 65 {
        id.push(65);
        i = i + 1;
    }
    return 1;
}

fn h2o_send_json_response(handle: u64, status: u16, body: const u8[:]) -> i32 {
    assert(body.len > 0 && body[0] == 123);
    if handle == 2 { return -1; }
    return 0;
}
""")
            (shared / "json/presentation/json_response_owner.goose").write_text("""
fn yyjson_write_archive_result(id: const u8[:], archived: bool, out: u8[>..]&) -> i32 {
    assert(archived);
    if id[0] == 66 { return -1; }
    out.push(123);
    out.push(125);
    return 0;
}

fn yyjson_write_error(code: const u8[:], out: u8[>..]&) -> i32 {
    assert(code == "invalid");
    out.push(123);
    out.push(125);
    return 0;
}
""")
            source = root.with_name("dispatch_test.goose")
            source.write_text("""
import modules.books.presentation.endpoints.archive_endpoint;

fn save(port: ItemRepositoryPort, id: const u8[:]) -> PortError {
    assert(id[0] != 88);
    return PortError.Ok;
}

fn main() {
    let cfg = HttpEndpointConfig { max_body_bytes: 32, h2o_host_handle: 1 };
    let port = ItemRepositoryPort { repo_handle: 1, timeout_ms: 100 };
    let uc = ArchiveUseCase { port: port, max_id_len: 64 };
    let request, poll = next_archive_request(cfg);
    assert(poll == RequestPoll.Ready && request.command.item_id.len == 0);
    let bad = ArchiveItemCommand { item_id: [88], item_id_len: 1 };
    let rejected, sent = handle_archive_request(cfg, 1, 33, bad, uc, save);
    assert(rejected.status_code == 400 && sent == DispatchError.Ok);
    let valid = ArchiveItemCommand { item_id: [65], item_id_len: 1 };
    let frame, err = handle_archive_request(cfg, 2, 32, valid, uc, save);
    assert(frame.status_code == 200 && err == DispatchError.SendFailed);
    let fail = ArchiveItemCommand { item_id: [66], item_id_len: 1 };
    let fallback, failed = handle_archive_request(cfg, 1, 32, fail, uc, save);
    assert(fallback.status_code == 500 && failed == DispatchError.EncodeFailed);
}
""")
            result = check(tmp, source, run_pure=True)
            self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
            self.assertNotIn("warning:", result.stdout + result.stderr)

    def test_shared_mirrors(self):
        for target in ("goose-sdk", "goose-backend"):
            base = STACK / target / "code-structures/goose"
            for path in (base / "modules").rglob("*.toml"):
                mirror = base / "shared" / path.relative_to(base / "modules")
                expected = path.read_text().replace("comment-structures/modules/",
                                                    "comment-structures/shared/")
                expected = expected.replace("modules.{module}.", "modules.shared.{module}.")
                expected = expected.replace("goose-backend/modules/{module}/",
                                            "goose-backend/modules/shared/{module}/")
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
                    source = exercise(root, client)
                    self.assertFalse(list(tmp.rglob("*.build")))
                    for path in (root, source):
                        result = check(tmp, path)
                        self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
                        self.assertNotIn("warning:", result.stdout + result.stderr)


if __name__ == "__main__":
    unittest.main()
