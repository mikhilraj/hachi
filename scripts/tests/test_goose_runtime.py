"""Type-check rendered Goose runtime modules offline without linking or executing host code."""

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
fn main() {
    let store = HostItemStore { store_handle: 1, writes_recorded: 0 };
    var facade = build_runtime_facade(store);
    let input = CloseItemInput { item_id: [1], active: true };
    let out, err = runtime_close_item(facade, input);
    assert(err == AppError.None && !out.active);
    let clock = ClockAdapter { monotonic_offset_ms: 1 };
    assert(clock_adapter_monotonic_ms(clock) != 0);
}
"""
PORTABLE = """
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
}
"""


def layout(category):
    path = RUNTIME / "folder-structures" / (category + ".toml")
    return tomllib.loads(path.read_text(encoding="utf-8"))["paths"]


def materialize(tmp, tree, native):
    # Only emit .goose sources, never any .build instructions or external bridge code.
    imports = []
    source = tmp / layout("workspace")["entrypoint"]
    for path in sorted(CODE.rglob("*.toml")):
        doc = tomllib.loads(path.read_text(encoding="utf-8"))
        meta = doc["metadata"]
        layer, category = meta["layer"], meta["category"]
        if not native and layer in ("composition_root", "infrastructure", "shared"):
            continue
        if layer == "composition_root":
            pattern = layout(layer)["wiring_dir"]
        elif category == "dependency_owner":
            pattern = layout(category)["shared_root"]
        elif path.is_relative_to(CODE / tree):
            key = "app_path" if tree == "modules" else "shared_path"
            pattern = layout(f"{layer}/{category}")[key]
        else:
            continue
        folder = tmp / pattern.format(module="books", capability="clock", layer="infrastructure")
        stems = {"dependency_owner": "clock_adapter", "adapters": "item_store"}
        stem = stems.get(category, path.stem)
        output = folder / meta.get("file_name", stem + ".goose")
        if output.suffix != ".goose" or not output.resolve().is_relative_to(tmp.resolve()):
            raise ValueError(output)
        folder.mkdir(parents=True, exist_ok=True)
        with output.open("x", encoding="utf-8") as stream:
            module = "shared.books" if layer == "composition_root" and tree == "shared" else "books"
            stream.write(doc["template"]["code"].replace("{module}", module))
        name = ".".join(output.relative_to(source.parent).with_suffix("").parts)
        imports.append(f"import {name};\n")

    source.write_text("".join(imports) + (NATIVE if native else PORTABLE), encoding="utf-8")
    return source


class GooseRuntimeExamples(unittest.TestCase):
    def test_mirrors(self):
        for path in (CODE / "modules/_template").rglob("*.toml"):
            mirror = CODE / "shared" / path.relative_to(CODE / "modules")
            expected = path.read_text().replace("comment-structures/modules/",
                                                "comment-structures/shared/")
            expected = expected.replace("modules.{module}.", "modules.shared.{module}.")
            self.assertEqual(expected, mirror.read_text(), path)

    def test_check_offline(self):
        compiler = shutil.which(os.environ["GOOSE"]) if os.environ.get("GOOSE") else None
        if not compiler:
            self.skipTest("Set GOOSE to the Goose language compiler")
        for tree in ("modules", "shared"):
            for native in (False, True):
                with self.subTest(tree=tree, native=native), tempfile.TemporaryDirectory() as temp:
                    tmp = Path(temp)
                    home = tmp / "home"
                    home.mkdir()
                    env = dict(PATH=os.defpath, HOME=str(home), TMPDIR=str(home),
                               GOOSE_HOME=str(home / ".goose"))
                    source = materialize(tmp, tree, native)
                    self.assertFalse(list(tmp.rglob("*.build")))
                    result = subprocess.run(
                        [compiler, "check", "--offline", "--color", "never", source],
                        cwd=tmp, env=env, capture_output=True, text=True, timeout=30)
                    self.assertEqual(0, result.returncode, result.stdout + result.stderr)
                    self.assertNotIn("warning:", result.stdout + result.stderr)


if __name__ == "__main__":
    unittest.main()
