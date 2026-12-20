"""The registry, module templates and feature-layer checks must agree."""

import itertools
from pathlib import Path
import re
import tomllib
import unittest

from .test_declaration_lexer import check_config as config

ROOT = Path(__file__).resolve().parents[2]


def failures(target, layers):
    result = config.Result("manifest")
    config.check_module_layers(target, list(layers), "test", result)
    return result.failures


class ProductLayerTests(unittest.TestCase):
    def test_registered_owners_are_complete_and_disjoint(self):
        registry = tomllib.loads((ROOT / config.REGISTRY_FILE).read_text())["targets"]
        groups = (config.LAYERED_TARGETS, config.API_TARGETS, config.CLIENT_TARGETS,
                  config.FIXED_TARGETS, {"desktop", "react-web", "graphics", "python-worker"})
        covered = set.union(set(), *groups)
        self.assertEqual(sum(map(len, groups)), len(covered))
        self.assertEqual(covered, {k for k, row in registry.items() if row["status"] == "active"})

    def test_all_layer_subsets_including_wrong_facades_and_non_layers(self):
        for group, public, foreign in ((config.LAYERED_TARGETS, "presentation", "api"),
                                       (config.API_TARGETS, "api", "presentation")):
            for target in group:
                for bits in itertools.product((True, False), repeat=6):
                    roles = ("domain", "application", "infrastructure", public, foreign, "testing")
                    selected = set(itertools.compress(roles, bits))
                    legal = bits[0] and (bits[1] or not bits[3]) and not (bits[4] or bits[5])
                    self.assertEqual(not failures(target, selected), legal, (target, selected))
                self.assertTrue(failures(target, ["domain", "domain"]))

    def test_clients_cannot_declare_owned_implementation_or_tooling(self):
        for target in config.CLIENT_TARGETS:
            self.assertFalse(failures(target, ["presentation"]))
            for layer in ("api", "domain", "application", "testing", "common", "composition_root"):
                self.assertTrue(failures(target, ["presentation", layer]))
                self.assertTrue(failures(target, [layer]))
        for target in config.FIXED_TARGETS:
            self.assertIn("exemptions", failures(target, ["presentation"])[0])
        self.assertFalse(failures("desktop", ["commands"]))
        self.assertTrue(failures("desktop", ["app"]))
        for layer in ("features", "entities", "app"):
            self.assertFalse(failures("react-web", [layer]))
        self.assertTrue(failures("react-web", ["features", "entities"]))

    def test_optional_worker_packages_and_graphics_crates(self):
        self.assertFalse(failures("python-worker", ["api"]))
        self.assertFalse(failures("python-worker", ["application", "infrastructure", "api"]))
        self.assertTrue(failures("python-worker", ["domain"]))
        self.assertTrue(failures("python-worker", ["testing"]))
        layout = tomllib.loads((ROOT / "graphics/folder-structures/workspace.toml").read_text())
        paths = set()
        for owner, roles in config.GRAPHICS_OWNERS.items():
            result = config.Result("manifest")
            config.check_module_layers("graphics", list(roles), "test", result, owner)
            self.assertEqual(result.failures, [])
            paths.update(f"graphics/crates/{owner}/{role}/" for role in roles)
        self.assertEqual(paths, {r["path"] for r in layout["members"].values()
                                 if r["path"].startswith("graphics/crates/") and
                                 not r["path"].startswith("graphics/crates/shared/")})
        for owner, role in (("metal", "domain"), ("unknown", "domain"), ("graphics", "api")):
            result = config.Result("manifest")
            config.check_module_layers("graphics", [role], "test", result, owner)
            self.assertTrue(result.failures)

    def test_shipped_module_samples_use_declared_product_roles(self):
        template = (ROOT / "templates/product/product.toml").read_text()
        targets = set()
        for block in re.findall(r"(?ms)^# \[sample target=[^\]]+\]\n(.*?)^# \[end sample\]", template):
            data = tomllib.loads(re.sub(r"(?m)^# ?", "", block[block.index("# [[modules]]"):]))
            for row in data["modules"]:
                target = row["target"]
                targets.add(target)
                self.assertEqual(failures(target, row["layers"]), [], target)
        self.assertEqual(targets, set.union(set(), config.LAYERED_TARGETS, config.API_TARGETS,
                                           config.CLIENT_TARGETS, {"desktop", "react-web"}))
