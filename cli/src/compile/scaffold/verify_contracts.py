"""Materialize pinned release bundles in a fresh CI checkout (Python 3.9+)."""
import hashlib
import json
from pathlib import Path
import re
import shutil
import tarfile
import urllib.request


SEAM_KEYS = {"uniffi": "uniffi_api_version", "c-abi": "c_abi_version",
             "wasm-runtime": "wasm_runtime_api_version"}


def require(ok, message):
    if not ok:
        raise SystemExit(message)


def uint(value):
    require(type(value) is int and 0 <= value < 2**32, "invalid protocol version")
    return value


def strings(value):
    return isinstance(value, list) and all(isinstance(item, str) for item in value)


def fixture_digest(value):
    require(isinstance(value, str) and re.fullmatch("sha256:[0-9a-f]{64}", value),
            "invalid fixture digest")


def relative(name):
    path = Path(name)
    require(path.parts and not path.is_absolute() and ".." not in path.parts
            and "\\" not in name and ":" not in name, f"invalid path: {name}")
    return path


def verify(path, expected):
    with path.open("rb") as stream:
        hasher = hashlib.sha256()
        for chunk in iter(lambda: stream.read(1024 * 1024), b""):
            hasher.update(chunk)
        digest = hasher.hexdigest()
    require("sha256:" + digest == expected, f"digest mismatch: {path}")


def fetch(pin, dest, manifest, payload):
    name = pin["id"]
    require(str(relative(name)) == name and "/" not in name, "invalid artifact id")
    require(re.fullmatch(r"(0|[1-9][0-9]*)(\.(0|[1-9][0-9]*)){2}", pin["version"])
            and all(int(n) < 2**64 for n in pin["version"].split(".")), "invalid version")
    require(re.fullmatch("[0-9a-f]{40}", pin["git_commit"]), "invalid commit")
    url = pin["bundle_url"]
    require(re.fullmatch(r"https://[^/@?#\s]+/[^@?#\s]+", url), "invalid bundle URL")
    dest.mkdir(parents=True)
    archive = cache / "download.tar.gz"
    urllib.request.urlretrieve(url, archive)
    verify(archive, pin["bundle_sha256"])
    with tarfile.open(archive, "r:gz") as bundle:
        total = 0
        for count, member in enumerate(bundle, 1):
            total += member.size
            require(count <= 4096 and total <= 256 * 1024 * 1024, "archive limit exceeded")
            if member.isdir():
                if member.name not in (".", "./"):
                    relative(member.name)
                continue
            require(member.isfile(), f"unexpected archive entry: {member.name}")
            path = dest / relative(member.name)
            path.parent.mkdir(parents=True, exist_ok=True)
            with bundle.extractfile(member) as src, path.open("xb") as dst:
                shutil.copyfileobj(src, dst)
    archive.unlink()
    verify(dest / manifest, pin["manifest_sha256"])
    data = json.loads((dest / manifest).read_bytes())
    require(uint(data["schema_version"]) == 1, "unsupported manifest")
    for field in ("id", "version", "git_commit"):
        require(data[field] == pin[field], f"{name}: {field} mismatch")
    for key, digest in data.get(payload, {}).items():
        verify(dest / relative(key), digest)
    return data


def generated(mapping, expected):
    for name, key in mapping.items():
        path = relative(name)
        resolved = path.resolve()
        require(resolved.is_relative_to(Path.cwd()), f"external file: {name}")
        require(not path.is_relative_to(cache) and not resolved.is_relative_to(cache.resolve()),
                f"generated file inside cache: {name}")
        verify(path, expected[key])


lock = json.loads(Path("contracts.lock.json").read_bytes())
require(uint(lock["schema_version"]) == 1, "unsupported lock")
compat = lock.get("compatibility", {})
for field in SEAM_KEYS.values():
    if compat.get(field) is not None:
        uint(compat[field])
fixtures = lock.get("fixtures", {})
require(fixtures.get("language") is None or isinstance(fixtures["language"], str),
        "invalid fixture language")
require(strings(fixtures.get("required_suites", [])), "invalid required suites")
expected_tree = fixtures.get("fixtures_sha256")
if expected_tree is not None:
    fixture_digest(expected_tree)
cache = Path(".contracts-cache")
cache.mkdir()
contract = lock["contract"]
data = fetch(contract, cache / "contract", "contract-manifest.json", "files")
require(data["host_only_surfaces_excluded"] is True, "host-only surfaces present")
wire = data["seams"]["wire"]
lo, hi = uint(wire["min_supported"]), uint(wire["current"])
minimum = compat.get("min_wire_protocol_version")
current = compat.get("wire_protocol_version")
require(lo <= (lo if minimum is None else uint(minimum))
        <= (hi if current is None else uint(current)) <= hi, "incompatible wire versions")
index = data.get("fixtures")
if index is not None:
    fixture_digest(index["tree_sha256"])
    suites = index.get("suites", {})
    require(isinstance(suites, dict) and all(strings(ids) for ids in suites.values()),
            "invalid fixture suites")
if expected_tree is not None:
    require(index is not None and expected_tree == index["tree_sha256"], "fixture tree mismatch")
generated(lock.get("generated_files", {}), data.get("files", {}))
for pin in lock.get("upstream_artifacts", []):
    require(pin["contract_version"] == contract["version"]
            and pin["contract_bundle_sha256"] == contract["bundle_sha256"], "diamond digest skew")
    upstream = fetch(pin, cache / "upstream" / pin["id"],
                     "upstream-artifact-manifest.json", "bindings")
    for key in ("producer_target", "seam", "contract_version", "contract_bundle_sha256"):
        require(upstream[key] == pin[key], f"upstream {key} mismatch")
    version = uint(upstream["seam_api_version"])
    require(version == uint(pin["seam_api_version"]), "upstream seam version mismatch")
    expected = compat.get(SEAM_KEYS.get(pin["seam"]))
    require(expected is None or expected == version, "incompatible seam version")
    for name, binary in upstream.get("binaries", {}).items():
        require(re.fullmatch("sha256:[0-9a-f]{64}", binary["sha256"]), f"{name}: binary digest")
        size, limit = binary["size_bytes"], binary.get("max_budget_bytes")
        require(type(size) is int and 0 <= size < 2**64, f"{name}: binary size")
        require(limit is None or (type(limit) is int and size <= limit < 2**64),
                f"{name}: over size budget")
        alignment = binary.get("page_alignment_bytes")
        require(alignment is None or uint(alignment) == 16384, f"{name}: page alignment")
        debug = binary.get("debug_assertions")
        require(debug is None or debug is False, f"{name}: debug assertions")
    generated(pin.get("generated_files", {}), upstream.get("bindings", {}))
