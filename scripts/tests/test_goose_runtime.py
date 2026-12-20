"""Check native wiring and execute the pure portable runtime offline without host bridges."""

import os
from pathlib import Path
import shutil
import subprocess
import tempfile
import tomllib
import unittest


RUNTIME = Path(__file__).resolve().parents[2] / "goose-runtime"
CODE = RUNTIME / "code-structures/goose"
NATIVE = """
import src.wiring.wiring;
import modules.shared.clock.infrastructure.clock_adapter;
fn main() {
    let store = HostItemStore { store_handle: 1, writes_recorded: 0 };
    var facade = build_runtime_facade(store);
    let input = CloseItemInput { item_id: [1], active: true };
    let out, err = runtime_close_item(facade, input);
    assert(err == AppError.None && !out.active);
    assert(facade.close_item.store.writes_recorded == 1);
    let bad = CloseItemInput { item_id: [2], active: true };
    let empty, failed = runtime_close_item(facade, bad);
    assert(failed == AppError.Unavailable && facade.close_item.store.writes_recorded == 1);
    let clock = ClockAdapter { monotonic_offset_ms: 1 };
    assert(clock_adapter_monotonic_ms(clock) == 100);
}
"""
PORTABLE = """
import src.runtime;
fn save_in_memory(port: ItemStorePort&, state: ItemState) -> ItemError {
    assert(!state.active);
    port.writes_recorded = port.writes_recorded + 1;
    return ItemError.None;
}

fn main() {
    let port = ItemStorePort { store_handle: 1, writes_recorded: 0 };
    let use_case = CloseItemUseCase { store: port };
    var facade = ItemFacade { close_item: use_case };
    let input = CloseItemInput { item_id: [1], active: true };
    let out, err = item_facade_close(facade, input, save_in_memory);
    assert(err == AppError.None && !out.active);
    assert(facade.close_item.store.writes_recorded == 1);
    let missing = CloseItemInput { item_id: [], active: true };
    let empty, invalid = item_facade_close(facade, missing, save_in_memory);
    assert(invalid == AppError.InvalidArgument);
    let closed = CloseItemInput { item_id: [1], active: false };
    let ignored, conflict = item_facade_close(facade, closed, save_in_memory);
    assert(conflict == AppError.ItemAlreadyClosed);
    assert(facade.close_item.store.writes_recorded == 1);
}
"""


def layout(category):
    path = RUNTIME / "folder-structures" / (category + ".toml")
    return tomllib.loads(path.read_text(encoding="utf-8"))["paths"]


def materialize(tmp, tree, native, *, entry=False):
    # Only emit .goose sources, never any .build instructions or external bridge code.
    source = tmp / layout("workspace")["entrypoint"]
    for path in sorted(CODE.rglob("*.toml")):
        doc = tomllib.loads(path.read_text(encoding="utf-8"))
        meta = doc["metadata"]
        layer, category = meta["layer"], meta["category"]
        if not native and (category in ("entrypoint", "wiring") or layer in ("infrastructure", "shared")):
            continue
        if category == "entrypoint":
            pattern = str(Path(layout(layer)["main_file"]).parent)
        elif layer == "composition_root":
            pattern = layout(layer)["wiring_dir" if category == "wiring" else "root"]
        elif category == "dependency_owner":
            pattern = layout(category)["shared_root"]
        elif path.is_relative_to(CODE / tree):
            key = "app_path" if tree == "modules" else "shared_path"
            pattern = layout(f"{layer}/{category}")[key]
        else:
            continue
        if category == "dependency_owner":
            pattern = pattern.format(capability=meta["capability"], layer=meta["owner_layer"])
        folder = tmp / pattern.format(module="books")
        output = folder / meta["file_name"]
        if output.suffix != ".goose" or not output.resolve().is_relative_to(tmp.resolve()):
            raise ValueError(output)
        folder.mkdir(parents=True, exist_ok=True)
        with output.open("x", encoding="utf-8") as stream:
            module = "shared.books" if layer == "composition_root" and tree == "shared" else "books"
            stream.write(doc["template"]["code"].replace("{module}", module))

    if entry:
        if not source.is_file():
            raise ValueError(f"Missing native entry at {source}")
        return source
    driver = source.with_name("exercise.goose")
    driver.write_text(NATIVE if native else PORTABLE, encoding="utf-8")
    return driver


class GooseRuntimeExamples(unittest.TestCase):
    def test_mirrors(self):
        for path in (CODE / "modules/_template").rglob("*.toml"):
            mirror = CODE / "shared" / path.relative_to(CODE / "modules")
            expected = path.read_text().replace("comment-structures/modules/",
                                                "comment-structures/shared/")
            expected = expected.replace("modules.{module}.", "modules.shared.{module}.")
            self.assertEqual(expected, mirror.read_text(), path)

    def test_native_owners(self):
        sidecars = []
        for path in CODE.rglob("*.toml"):
            doc = tomllib.loads(path.read_text())
            if "extern fn " in doc["template"]["code"]:
                self.assertEqual(doc["metadata"]["category"], "dependency_owner", path)
                self.assertEqual(doc["metadata"]["owner_layer"], "infrastructure", path)
            if "build_sidecar" in doc:
                self.assertEqual(doc["metadata"]["category"], "entrypoint", path)
                sidecars.append(doc["build_sidecar"]["filename"])
        main = Path(layout("workspace")["entrypoint"])
        self.assertEqual(main, Path(layout("composition_root")["main_file"]))
        self.assertEqual(main.with_suffix(".build"), Path(layout("composition_root")["main_build"]))
        self.assertEqual(sidecars, [main.with_suffix(".build").name])

    def test_check_offline(self):
        compiler = shutil.which(os.environ["GOOSE"]) if os.environ.get("GOOSE") else None
        if not compiler:
            self.skipTest("Set GOOSE to the Goose language compiler")
        for tree in ("modules", "shared"):
            for native, entry in ((False, False), (True, False), (True, True)):
                with self.subTest(tree=tree, native=native, entry=entry), tempfile.TemporaryDirectory() as temp:
                    tmp = Path(temp)
                    home = tmp / "home"
                    home.mkdir()
                    env = dict(PATH=os.defpath, HOME=str(home), TMPDIR=str(home),
                               GOOSE_HOME=str(home / ".goose"))
                    source = materialize(tmp, tree, native, entry=entry)
                    self.assertFalse(list(tmp.rglob("*.build")))
                    command = ["check"] if native else ["run", "--debug"]
                    result = subprocess.run(
                        [compiler, *command, "--offline", "--color", "never", source],
                        cwd=tmp, env=env, capture_output=True, text=True, timeout=30)
                    self.assertEqual(0, result.returncode, result.stdout + result.stderr)
                    self.assertNotIn("warning:", result.stdout + result.stderr)


if __name__ == "__main__":
    unittest.main()
