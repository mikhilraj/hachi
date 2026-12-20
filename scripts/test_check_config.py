"""Regression tests for configuration checks and declaration evaluation."""

import copy
import io
import re
import sys
import tempfile
import unittest
from contextlib import redirect_stderr, redirect_stdout
from functools import cache
from pathlib import Path
from unittest import mock

if __package__:
    from .tests import test_declaration_lexer as lexer
else:
    from tests import test_declaration_lexer as lexer

check_config = lexer.check_config


@cache
def _library_stack():
    stack = Path(check_config.__file__).resolve().parent.parent
    return check_config.Context(stack / "examples/library", stack_root=stack)


def library_context():
    """Parse the shared stack once and isolate each test's changes to the app."""
    ctx = copy.copy(_library_stack())
    ctx.toml = {path: copy.deepcopy(data) if path in ctx.app_files else data
                for path, data in ctx.toml.items()}
    return ctx


class ProductConfigurationTests(unittest.TestCase):
    def fixture(self, files):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        stack, app = Path(tmp.name) / "stack", Path(tmp.name) / "app"
        stack.mkdir()
        app.mkdir()
        for name, text in files.items():
            root = app if name.startswith(("config/", "product/")) else stack
            path = root / name
            path.parent.mkdir(parents=True, exist_ok=True)
            path.write_text(text, encoding="utf-8")
        return check_config.Context(app, stack_root=stack)

    def test_config_anchors_resolve_to_the_same_stack_and_product(self):
        ctx = self.fixture({})
        for path in ("product/contracts/accounts.toml", "stack/rust-sdk/design-rules/api.toml"):
            for anchor in (".hachi/", ".code-generation-config/"):
                self.assertEqual(check_config.resolve(ctx, ctx.app_root, anchor + path), ctx.path(path))
                self.assertEqual(check_config.layer_path(anchor + path), path)
        self.assertEqual(check_config.failure_app_file(".hachi/product/product.toml: invalid"),
                         "product/product.toml")

    def test_indented_and_detached_decision_rows_are_not_evidence(self):
        row = "| P-" + "9 | x | x | x | confirm-later |\n"
        for indent in ("    ", "\t", ""):
            ctx = self.fixture({"product/DECISIONS.md": "| ID | Answer |\n|---|---|\n\n" + indent + row})
            self.assertEqual(check_config.ledger_rows(ctx, "product/DECISIONS.md"), {})

    def test_stack_history_allows_row_groups_but_not_code(self):
        path = "_blueprints/DECISIONS.md"
        ctx = self.fixture({path: "| ID | Answer |\n|---|---|\n| L-01 | a |\n\n"
                                   "| L-03 | b |\n\n    | L-05 | example |\n"})
        self.assertEqual(set(check_config.ledger_rows(ctx, path)), {"L-01", "L-03"})

    def test_connected_citation_belongs_to_the_first_marker(self):
        marker = "confirm"
        line = f"[{marker} L-125] and L-126 followed by [{marker}]"
        self.assertEqual([check_config.marker_citations(line, m)
                          for m in check_config.CONFIRM_MARKER.finditer(line)], [["L-125", "L-126"], []])

    def test_aligned_compliance_table_and_indented_example(self):
        lines = ["Rule ID | File", ":--|--:", "unknown | bad.toml"]
        self.assertEqual(list(check_config.rule_tables("\n".join(lines))), [(3, ["unknown", "bad.toml"])])
        self.assertEqual(list(check_config.rule_tables("\n".join("    " + line for line in lines))), [])

    def test_array_items_do_not_start_tables(self):
        ctx = self.literal_context(check_config.MODEL_OPACITY_FILE,
                                   '[client]\nitems = [ # ]\n["grep_patterns"]\n]\nname = "BlueRiver"')
        failure, = check_config.check_literal_names(ctx).failures
        self.assertIn(":5:", failure)

    def test_unreadable_literal_source(self):
        name = "rust-sdk/note.md"
        ctx = self.literal_context(name, "")
        ctx.path(name).write_bytes(b"BlueRiver\xff")
        failure, = check_config.check_literal_names(ctx).failures
        self.assertIn(name, failure)
        self.assertIn("UTF-8", failure)

    def test_mirror_prefix_only_normalized_inside_reference(self):
        text = 'row = { notes = "own/x", comment_structure_ref = "own/x", more = "own/x" }'
        lines, wrong = check_config.normalise_refs(text, "own/", "other/")
        self.assertEqual(lines, [text.replace('ref = "own/', 'ref = "comment-structures/')])
        self.assertFalse(wrong)

    def test_goose_mirror_adjusts_only_own_path_and_imports(self):
        folder = "goose-backend/code-structures/goose"
        base = "goose-backend/modules/{module}/domain/item.goose"
        shared = base.replace("modules/", "modules/shared/")
        code = ('[template]\ncode = """\n/*\n## Path\n' + base + '\n*/\n'
                'import modules.{module}.domain.errors.error;\n'
                '// example ' + base + '\nstruct Item {}\n"""\n')
        twin = code.replace(base, shared, 1).replace("import modules.", "import modules.shared.")
        path = folder + "/shared/_template/item.toml"
        for text, valid in ((twin, True), (code, False),
                            (twin.replace(shared, base), False),
                            (twin.replace(shared, shared.replace("item.goose", "other.goose")), False),
                            (twin.replace(base, shared), False),
                            (twin.replace("struct Item", "struct Other"), False)):
            with self.subTest(text=text):
                ctx = self.fixture({folder + "/modules/_template/item.toml": code, path: text})
                result = check_config.Result("mirrors")
                check_config.compare_code_mirror(ctx, result, ctx.path(folder))
                self.assertEqual(not result.failures, valid, result.failures)

    def test_safety_scope_boundaries(self):
        table = {"binds": ["one"], "excludes": {"c-lib": "L-01"}}
        for scope, suffix in (("redaction", "-preview"), ("rule:scope.host", "s")):
            result = check_config.Result("scopes")
            known = ({"L-01": "c-lib exempt from " + scope + suffix}, {}, {}, re.compile(r"(?!)"))
            check_config.check_pair(result, "example", table, ["one", "c-lib"], known, [scope], True)
            self.assertTrue(any("safety-critical" in f for f in result.failures))

    def test_scan_roots_requires_a_table(self):
        ctx = library_context()
        path = ctx.path(check_config.MODEL_OPACITY_FILE)
        ctx.toml[path] = dict(ctx.toml[path], scan_roots=True)
        self.assertTrue(any("scan_roots" in f for f in check_config.check_scopes(ctx).failures))

    def test_bookkeeping_paths_and_non_target_vocabulary(self):
        files = {top + "/.meta.json": '"BlueRiver"' for top in ("_blueprints", "templates", "repo-scripts")}
        ctx = self.fixture({**files, check_config.VOCABULARY_FILE:
                            '[words]\nlist = ["BlueRiver"]\n[patterns]\nlist = []\n',
                            "rust-backend/.meta.json": '"product/absent.toml"',
                            "rust-backend/design-rules/test.toml": ""})
        failures = check_config.check_product_words(ctx).failures
        for path in files:
            self.assertTrue(any(path in f for f in failures), failures)
        result = check_config.Result("manifest")
        self.assertEqual(check_config.prose_product_paths(ctx, result)[0], 1)
        self.assertIn("absent.toml", result.failures[0])

    def test_all_implementing_targets_require_current_owners(self):
        ctx = library_context()
        owners = ctx.toml[ctx.path(check_config.FEATURE_SCOPE_FILE)]["features"][0]["owners"]
        for key in ("rust_sdk", "kotlin_sdk", "kotlin_app"):
            name = owners.pop(key)
            self.assertIn("owners." + key, check_config.check_manifest(ctx).failures[0])
            owners[key] = name
        module = next(m for m in check_config.manifest_rows(ctx)
                      if m["target"] == "rust-backend" and m["name"] == owners["backend"])
        module["phase"] = 2
        self.assertIn("owners.backend", check_config.check_manifest(ctx).failures[0])

    def test_required_keys_need_data_paths_and_a_table(self):
        ctx = library_context()
        path = ctx.path(check_config.MODEL_OPACITY_FILE)
        for value, word in ((True, "table"), ({"required_x": ["key"]}, "required_x")):
            ctx.toml[path] = dict(ctx.toml[path], data=value)
            self.assertTrue(any(word in f for f in check_config.check_data_refs(ctx).failures))

    def test_todo_deduplicates_numeric_colons_in_filename(self):
        name = "config/a:42:b.ini"
        ctx = self.fixture({name: "[fill] value", "templates/" + name: "",
                            check_config.ONBOARDING_FILE: '[[steps]]\nstep = 1\ntitle = "Settings"\nwhy = "Set"\n'
                            f'files = ["{name}"]\nneeds_targets = []\nafter = []\n'})
        output = io.StringIO()
        with mock.patch.object(check_config, "CHECKS", (check_config.check_fill_markers,)), redirect_stdout(output):
            check_config.todo_report(ctx)
        self.assertNotIn("fill-markers: " + name, output.getvalue())
        self.assertIn(name, output.getvalue())

    def test_fenced_decisions_do_not_supply_rows_or_confirmations(self):
        marker = "confirm"
        rid = "P-" + "99"
        for fence in ("~~~", "````"):
            ctx = self.fixture({
                "_blueprints/DECISIONS.md": "| L-01 | answered |\n",
                "product/DECISIONS.md": f"| ID | Answer |\n|---|---|\n{fence}md\n"
                                        f"| {rid} | x | x | x | confirm-later |\n{fence}\n",
                "product/note.md": f"[{marker}] {rid}",
            })
            self.assertEqual(check_config.ledger_rows(ctx, "product/DECISIONS.md"), {})
            self.assertIn(rid, check_config.check_confirm_markers(ctx).failures[0])

    def test_visible_confirmation_after_owner_label(self):
        marker = "confirm"
        ctx = self.fixture({
            "_blueprints/DECISIONS.md": "| L-38 | x | x | x | deferred |\n",
            "product/notes.toml": f"# [owner]([{marker}] L-38)\n",
        })
        self.assertIn("L-38, a deferred row", check_config.check_confirm_markers(ctx).failures[0])

    def test_confirmation_inside_marker_continues_across_connectors(self):
        line = "[con" + "firm L-125] and L-38"
        self.assertEqual(check_config.marker_citations(line, check_config.CONFIRM_MARKER.search(line)),
                         ["L-125", "L-38"])

    def test_backend_feature_requires_an_implementing_owner(self):
        ctx = library_context()
        owners = ctx.toml[ctx.path(check_config.FEATURE_SCOPE_FILE)]["features"][0]["owners"]
        del owners["backend"]
        self.assertIn("owners.backend", check_config.check_manifest(ctx).failures[0])
        owners["backend"] = "dueback"
        self.assertIn("does not implement", check_config.check_manifest(ctx).failures[0])

    def test_feature_phase_is_an_integer_in_range(self):
        ctx = library_context()
        feature = ctx.toml[ctx.path(check_config.FEATURE_SCOPE_FILE)]["features"][0]
        for phase in (True, 1.0, 3, "early"):
            feature["phase"] = phase
            self.assertIn("invalid phase", check_config.check_manifest(ctx).failures[0])

    def test_compliance_examples_are_not_tables(self):
        table = "Rule ID | File\n---|---\nexample | bad.toml\n"
        self.assertEqual(list(check_config.rule_tables("~~~md\n" + table + "~~~")), [])
        self.assertEqual(list(check_config.rule_tables(table.replace("---|---\n", ""))), [])
        self.assertEqual(list(check_config.rule_tables(table.replace("---|---", "---|no"))), [])

    def test_override_comment_ref_resolves_from_target(self):
        name = "product/overrides/rust-sdk/code-structures/rust/example.toml"
        ctx = self.fixture({"rust-sdk/code-structures/base.toml": "", name: 'comment_structure_ref = "absent/"'})
        self.assertIn(name, check_config.check_comment_refs(ctx).failures[0])
        ctx.toml[ctx.path(name)]["comment_structure_ref"] = "code-structures/"
        self.assertEqual(check_config.check_comment_refs(ctx).failures, [])

    def test_safety_exclusion_needs_the_entire_target_id(self):
        table = {"binds": ["one", "two"], "excludes": {"c-lib": "L-01"}}
        for target, expected in (("static-lib", 1), ("c-lib", 0)):
            result = check_config.Result("scopes")
            known = ({"L-01": "redaction testing for " + target}, {}, {}, re.compile(r"(?!)"))
            check_config.check_pair(result, "example", table, ["one", "two", "c-lib"], known, ["redaction"], True)
            self.assertEqual(len(result.failures), expected, result.failures)

    def test_multiline_string_is_not_a_grep_table(self):
        text = '[client]\nnotes = """\n[grep_patterns]\n"""\nname = "BlueRiver"\nprovider = "RainCloud"\n'
        ctx = self.literal_context(check_config.MODEL_OPACITY_FILE, text)
        self.assertEqual(len(check_config.check_literal_names(ctx).failures), 2)

    def test_provider_words_must_be_clean_strings_used_by_features(self):
        ctx = library_context()
        ctx.citation_files = []  # Only the product answers are at issue here.
        words = ctx.toml[ctx.path(check_config.PROVIDERS_FILE)]["grep_patterns"]
        for values in ([], "northbook", {}, ["UnusedCloud"], [" northbook "], ["northbook", 1]):
            words["provider_words"] = values
            for check in (check_config.check_literal_names, check_config.check_data_refs):
                with self.subTest(values=values, check=check.__name__):
                    self.assertTrue(any("provider" in f for f in check(ctx).failures))

    def test_manifest_module_values_are_decoded(self):
        ctx = self.fixture({
            check_config.MANIFEST_FILE: '[[modules]]\nname = "skyline"\n',
            check_config.CLEAN_TARGETS_FILE: "rust-backend\n",
            "rust-backend/guide.toml": 'module = """skyline"""\n[nested]\nmodule = "sky\\u006cine"\n',
        })
        self.assertEqual(sum("module-name" in f for f in check_config.check_product_words(ctx).failures), 2)

    def test_metadata_is_scanned_for_vocabulary_and_error_codes(self):
        name = "rust-backend/.meta.json"
        ctx = self.fixture({
            check_config.VOCABULARY_FILE: '[words]\nlist = ["BlueRiver"]\n[patterns]\nlist = []\n',
            check_config.CLEAN_TARGETS_FILE: "rust-backend\n",
            name: '{"name": "BlueRiver", "error": "ERR_' + 'STORE_REJECTED"}',
        })
        failures = check_config.check_product_words(ctx).failures
        self.assertEqual(sum(name in f for f in failures), 2, failures)

    def test_mirror_refs_in_dotted_keys_and_inline_tables(self):
        for text in ('meta.comment_structure_ref = "%s"', 'meta = { comment_structure_ref = "%s" }'):
            lines, wrong = check_config.normalise_refs(text % (check_config.MODULES_SEGMENT + "domain/"),
                                                      check_config.SHARED_SEGMENT, check_config.MODULES_SEGMENT)
            self.assertEqual(wrong, [1])
            self.assertIn("comment-structures/domain/", lines[0])

    def test_boolean_excludes_is_a_scope_diagnostic(self):
        ctx = library_context()
        path = ctx.path(check_config.MODEL_OPACITY_FILE)
        ctx.toml[path] = copy.deepcopy(ctx.toml[path])
        ctx.toml[path]["grep_patterns"]["excludes"] = True
        self.assertTrue(any("excludes is not a table" in f for f in check_config.check_scopes(ctx).failures))

    def test_todo_matches_embedded_planned_paths_and_colon_line_numbers(self):
        paths = ["config/a:b.ini", "product/my settings.toml"]
        ctx = self.fixture({
            check_config.ONBOARDING_FILE: '[[steps]]\nstep = 1\ntitle = "Setup"\nwhy = "Configure"\n'
                                          f'files = {paths!r}\nneeds_targets = []\nafter = []\n',
            **{"templates/" + path: "" for path in paths},
            paths[0]: "[fi" + "ll] value",
            "rust-backend/rule.toml": '[data]\nsettings = ".code-generation-config/product/my settings.toml"',
        })
        output = io.StringIO()
        with mock.patch.object(check_config, "CHECKS", (check_config.check_fill_markers, check_config.check_data_refs)), \
                redirect_stdout(output):
            self.assertEqual(check_config.todo_report(ctx), 1)
        text = output.getvalue()
        self.assertEqual(text.count(paths[0]), 1, text)
        self.assertIn("rule.toml", text.split("other checks:")[0])

    def test_literal_name_documentation_lists_sources_and_exclusions(self):
        guide = _library_stack().path("_blueprints/GENERATION.md").read_text(encoding="utf-8")
        row = next(line for line in guide.splitlines() if line.startswith("| 6 |") and "literal-names" in line)
        for name in (*check_config.LITERAL_SCAN_EXCLUDED, check_config.PROVIDERS_FILE, "provider_words"):
            self.assertIn(name, row)

    def test_adjacent_confirmation_tag_checks_deferred_citation(self):
        marker = "confirm"
        ctx = self.fixture({
            "_blueprints/DECISIONS.md": "| L-38 | x | x | x | deferred |\n",
            "product/notes.toml": f"# [owner][{marker}] L-38\n# [link]({marker}) L-38\n",
        })
        failure, = check_config.check_confirm_markers(ctx).failures
        self.assertIn("L-38, a deferred row", failure)

    def test_short_ledger_rows_keep_table_context(self):
        rid = "P-" + "1"
        ctx = self.fixture({
            "_blueprints/DECISIONS.md": "| L-01 | Answer |\n",
            "product/DECISIONS.md": f"| ID | Answer |\n|---|---|\n| {rid} | Yes |\n| {rid} |\n| P-bad |\n",
        })
        failures = check_config.check_ledger(ctx).failures
        self.assertEqual(len(failures), 2, failures)
        self.assertTrue(any("lines 3, 4" in f for f in failures))
        self.assertTrue(any("invalid decision id 'P-bad'" in f for f in failures))

    def test_duplicate_feature_definitions_fail_both_inventories(self):
        ctx = library_context()
        features = ctx.toml[ctx.path(check_config.FEATURE_SCOPE_FILE)]["features"]
        features.append(dict(features[0], name="A different feature"))
        for check in (check_config.check_manifest, check_config.check_data_refs):
            with self.subTest(check=check.__name__):
                failure, = check(ctx).failures
                self.assertIn("duplicate feature id", failure)
                self.assertIn(features[0]["id"], failure)

    def test_feature_owners_must_exist_on_their_own_target(self):
        ctx = library_context()
        owners = ctx.toml[ctx.path(check_config.FEATURE_SCOPE_FILE)]["features"][0]["owners"]
        for key, original in list(owners.items()):
            with self.subTest(target=key):
                owners[key] = "shelving" if key != "kotlin_app" else "absent_owner"
                failure, = check_config.check_manifest(ctx).failures
                self.assertIn("owners." + key, failure)
                self.assertIn(owners[key], failure)
                owners[key] = original

    def test_module_positions_include_quoted_keys_and_inline_tables(self):
        ctx = self.fixture({
            check_config.MANIFEST_FILE: '[[modules]]\nname = "skyline"\n',
            check_config.VOCABULARY_FILE: "[words]\nlist = []\n[patterns]\nlist = []\n",
            check_config.CLEAN_TARGETS_FILE: "rust-backend\n",
            "rust-backend/guide.toml": '"module" = "skyline"\nrows = [{ module = \'skyline\' }]\n'
                                       'other-module = "skyline"\n',
        })
        failures = check_config.check_product_words(ctx).failures
        self.assertEqual([f.split(":")[1] for f in failures], ["1", "2"])
        self.assertTrue(all("module-name" in f for f in failures))

    def test_optional_forms_rejects_mixed_list(self):
        ctx = self.fixture({
            check_config.VOCABULARY_FILE: '[words]\nlist = []\n[patterns]\nlist = []\n'
                                          '[forms]\nlist = ["BlueRiver", 1]\n',
        })
        failure, = check_config.check_product_words(ctx).failures
        self.assertIn("[forms]", failure)

    def test_hyphenated_code_suffix_is_not_a_registry_field(self):
        ctx = self.fixture({"guide.toml": 'country-code = "US"\n'})
        self.assertEqual(check_config.check_product_words(ctx).failures, [])

    def test_compliance_rows_allow_omitted_leading_pipes(self):
        ctx = self.fixture({
            f"_cross_target/{check_config.COMPLIANCE_DIR}/guide.md":
                "Rule ID | File\n---|---\nunknown | invalid.toml\n",
            "product/compliance/rust-sdk.md": "Rule ID | File\n---|---\nproduct-rule | good.toml\n",
        })
        failures = check_config.check_compliance_rows(ctx).failures
        self.assertEqual(len(failures), 2, failures)
        for word in ("unknown", "invalid.toml"):
            self.assertTrue(any(word in f for f in failures), failures)
        self.assertEqual(check_config.product_compliance_row_ids(ctx, "rust-sdk"), {"product-rule"})

    def literal_context(self, name, text):
        return self.fixture({
            "config/project.toml": '[project]\nname = "BlueRiver"\n',
            check_config.PROVIDERS_FILE: '[grep_patterns]\nprovider_words = ["RainCloud"]\n',
            check_config.FEATURE_SCOPE_FILE: '[[features]]\nchannel = "RainCloud"\n',
            name: text,
        })

    def test_quoted_headers_end_literal_name_exemption(self):
        ctx = self.literal_context(check_config.MODEL_OPACITY_FILE,
                                   '["grep_patterns".names]\nname = "BlueRiver"\n'
                                   '["client"]\nname = "BlueRiver"\n')
        failure, = check_config.check_literal_names(ctx).failures
        self.assertIn(":4:", failure)

    def test_example_metadata_scanned_for_identity_and_provider(self):
        name = "examples/other/config/.meta.json"
        ctx = self.literal_context(name, '{"name":"BlueRiver","provider":"RainCloud"}')
        failures = check_config.check_literal_names(ctx).failures
        self.assertEqual(len(failures), 2, failures)
        self.assertTrue(all(name in f for f in failures))

    def test_empty_comment_reference_cannot_resolve_to_target(self):
        ctx = self.fixture({"rust-sdk/code-structures/rust/sample.toml": 'comment_structure_ref = ""\n'})
        failure, = check_config.check_comment_refs(ctx).failures
        self.assertIn("comment_structure_ref", failure)

    def test_quoted_comment_keys_check_mirror_ownership(self):
        for quote in ("'", '"'):
            text = f'{quote}comment_structure_ref{quote} = "{check_config.MODULES_SEGMENT}domain/"'
            lines, wrong = check_config.normalise_refs(text, check_config.SHARED_SEGMENT, check_config.MODULES_SEGMENT)
            self.assertEqual(wrong, [1])
            self.assertIn("comment-structures/domain/", lines[0])

    def test_explicit_empty_safety_list_reports_every_required_scope(self):
        ctx = self.fixture({check_config.INDEX_FILE: "[scope_convention]\nsafety_critical = []\n"})
        result = check_config.Result("scopes")
        enforced = check_config.safety_critical(ctx, result)
        self.assertEqual(enforced, set(check_config.REQUIRED_SAFETY_CRITICAL))
        self.assertEqual(len(result.failures), 8)

    def test_todo_uses_planned_filenames_verbatim(self):
        files = ["config/settings.ini", "config/user preferences.toml"]
        ctx = self.fixture({
            check_config.ONBOARDING_FILE: '[[steps]]\nstep = 1\ntitle = "Settings"\nwhy = "Configure"\n'
                                          f'files = {files!r}\nneeds_targets = []\nafter = []\n',
            **{"templates/" + path: "" for path in files},
        })
        ctx.app_errors = dict.fromkeys(files, "unreadable")
        output = io.StringIO()
        with mock.patch.object(check_config, "CHECKS", (check_config.check_fill_markers,)), redirect_stdout(output):
            self.assertEqual(check_config.todo_report(ctx), 1)
        failures = output.getvalue().split("check failures:")[-1]
        self.assertIn("step 1  Settings", failures)
        self.assertNotIn("other checks:", failures)
        for path in files:
            self.assertIn(f"fill-markers: {path}: unreadable", failures)

    def test_code_guards_run_without_vocabulary(self):
        with tempfile.TemporaryDirectory() as tmp:
            app, stack = Path(tmp) / "app", Path(tmp) / "stack"
            registry = app / check_config.APP_ERROR_CODES_FILE
            registry.parent.mkdir(parents=True)
            domain_code = "FIELD_" + "REJECTED_BY_STORE"
            registry.write_text(f'[[registry]]\ncode = "{domain_code}"\n', encoding="utf-8")
            stack.mkdir()
            readme = stack / "README.md"
            readme.write_text(f"ERR_{domain_code}\n", encoding="utf-8")
            ctx = check_config.Context(app, stack_root=stack)
            result = check_config.check_product_words(ctx)
            self.assertEqual(len(result.failures), 2, result.failures)
            self.assertTrue(any("is an app registry code" in line for line in result.failures))
            self.assertTrue(any("is not a stack rule" in line for line in result.failures))
            readme.write_text("Use the domain error code.\n", encoding="utf-8")
            self.assertEqual(check_config.check_product_words(ctx).failures, [])

    def test_module_names_are_checked_even_without_a_valid_vocabulary(self):
        with tempfile.TemporaryDirectory() as tmp:
            app, stack = Path(tmp) / "app", Path(tmp) / "stack"
            (app / "product").mkdir(parents=True)
            (app / check_config.MANIFEST_FILE).write_text(
                '[[modules]]\nname = "brightlake"\n', encoding="utf-8")
            (stack / "scripts").mkdir(parents=True)
            (stack / check_config.CLEAN_TARGETS_FILE).write_text("rust-backend\n", encoding="utf-8")
            (stack / "rust-backend").mkdir()
            target = stack / "rust-backend/guide.md"
            target.write_text("backend/crates/brightlake/domain\n", encoding="utf-8")
            for vocabulary in (None, "[broken", "[words]\nlist = []\n[patterns]\nlist = []\n"):
                with self.subTest(vocabulary=vocabulary):
                    if vocabulary is not None:
                        (app / check_config.VOCABULARY_FILE).write_text(vocabulary, encoding="utf-8")
                    ctx = check_config.Context(app, stack_root=stack)
                    failures = check_config.check_product_words(ctx).failures
                    self.assertEqual(sum("module-name" in f for f in failures), 2, failures)
                    self.assertEqual(sum(check_config.VOCABULARY_FILE in f for f in failures),
                                     int(vocabulary is None or vocabulary == "[broken"), failures)
            target.write_text("brightlake\n", encoding="utf-8")
            self.assertEqual(check_config.check_product_words(ctx).failures, [])

    def test_code_fields_use_decoded_values_and_scan_embedded_snippets(self):
        with tempfile.TemporaryDirectory() as tmp:
            app, stack = Path(tmp) / "app", Path(tmp) / "stack"
            app.mkdir()
            stack.mkdir()
            unknown = "NO_SUCH_DOMAIN_CODE"
            (stack / "sample.toml").write_text(
                f'[[rows]]\n"code" = "{unknown}"\n[[rows]]\n\'code\' = \'{unknown}\'\n'
                '[[rows]]\n"co\\u0064e" = "ESCAPED_\\u0041"\n', encoding="utf-8")
            (stack / "sample.json").write_text(
                f'[{{"code":\n "{unknown}"}}, {{"co\\u0064e": "ESCAPED_\\u0042"}}]', encoding="utf-8")
            (stack / "guide.md").write_text(f'"code":\n "{unknown}"\n', encoding="utf-8")
            ctx = check_config.Context(app, stack_root=stack)
            failures = check_config.check_product_words(ctx).failures
            self.assertEqual(len(failures), 6, failures)
            self.assertCountEqual([f.split(": ")[0] for f in failures if unknown in f],
                                  ["sample.toml:2", "sample.toml:4", "sample.json:2", "guide.md:2"])
            for decoded in ("ESCAPED_A", "ESCAPED_B"):
                self.assertTrue(any(decoded in f for f in failures), failures)
            result = check_config.Result("product-words")
            check_config.check_code_literals(ctx, result, {unknown, "ESCAPED_A", "ESCAPED_B"})
            self.assertEqual(result.failures, [])

    def test_stack_ledger_may_only_cite_its_own_rows(self):
        with tempfile.TemporaryDirectory() as tmp:
            app, stack = Path(tmp) / "app", Path(tmp) / "stack"
            (app / "product").mkdir(parents=True)
            (stack / "_blueprints").mkdir(parents=True)
            product, moved = "P-" + "1", "L-" + "77"
            (app / "product/DECISIONS.md").write_text(
                f"P-id | Answer\n---|---\n{product} | fills L-01\n{moved} | Earlier answer\n",
                encoding="utf-8")
            ledger = stack / "_blueprints/DECISIONS.md"
            for citation in (product, moved, "P-" + "99", "L-01"):
                with self.subTest(citation=citation):
                    ledger.write_text(f"| L-id | Answer |\n|---|---|\n| L-01 | See {citation} |\n",
                                      encoding="utf-8")
                    failures = check_config.check_ledger(check_config.Context(app, stack_root=stack)).failures
                    if citation == "L-01":
                        self.assertEqual(failures, [])
                    else:
                        self.assertEqual(len(failures), 1, failures)
                        self.assertIn(citation, failures[0])

    def test_product_ledger_validates_table_and_ids_before_counting_rows(self):
        with tempfile.TemporaryDirectory() as tmp:
            app, stack = Path(tmp) / "app", Path(tmp) / "stack"
            (app / "product").mkdir(parents=True)
            (stack / "_blueprints").mkdir(parents=True)
            (stack / "_blueprints/DECISIONS.md").write_text("| L-01 | Answer |\n", encoding="utf-8")
            ledger = app / "product/DECISIONS.md"
            ledger.touch()
            ctx = check_config.Context(app, stack_root=stack)
            header = "| P-id | Answer |\n|:---|---:|\n"
            rid = "P-" + "1"
            row = f"| {rid} | One |\n"
            for body, expected in (
                ("No decisions yet.", "missing Markdown"),
                (header + row + "| P-bad | Invalid |", "invalid decision id"),
                (header + row + "  " + row, "lines 3, 4"),
                (header + row + f"{rid} | Two", "lines 3, 4"),
            ):
                with self.subTest(body=body):
                    ledger.write_text(body, encoding="utf-8")
                    failures = check_config.check_ledger(ctx).failures
                    self.assertEqual(len(failures), 1, failures)
                    self.assertIn(expected, failures[0])
            for body in (header, header + row):
                ledger.write_text(body, encoding="utf-8")
                self.assertEqual(check_config.check_ledger(ctx).failures, [])

    def test_each_feature_row_needs_an_id(self):
        ctx = library_context()
        features = ctx.toml[ctx.path(check_config.FEATURE_SCOPE_FILE)]["features"]
        start = len(features) + 1
        features.extend(({"phase": 1, "name": "Unidentified feature"}, {"id": ""},
                         {"id": "  "}, {"id": 123}, "invalid"))
        for check in (check_config.check_manifest, check_config.check_data_refs):
            with self.subTest(check=check.__name__):
                failures = check(ctx).failures
                self.assertEqual(len(failures), 5, failures)
                for index, failure in enumerate(failures, start):
                    self.assertIn(f"[[features]] row {index}", failure)
                    self.assertIn("id", failure)

    def test_optional_exports_must_be_boolean(self):
        ctx = library_context()
        modules = check_config.manifest_rows(ctx)
        for target in ("rust-backend", "kotlin-app"):
            module = next(row for row in modules if row["target"] == target)
            module["exports"] = "false"
        failures = check_config.check_manifest(ctx).failures
        self.assertEqual(len(failures), 2, failures)
        self.assertTrue(all("boolean" in line and "exports" in line for line in failures))
        for module in modules:
            if module["target"] != "rust-sdk" and "exports" in module:
                module["exports"] = False
        self.assertEqual(check_config.check_manifest(ctx).failures, [])

    def test_linked_marker_uses_only_visible_citations(self):
        marker = "confirm"
        with tempfile.TemporaryDirectory() as tmp:
            app, stack = Path(tmp) / "app", Path(tmp) / "stack"
            (app / "product").mkdir(parents=True)
            (stack / "_blueprints").mkdir(parents=True)
            (stack / "_blueprints/DECISIONS.md").write_text(
                "| L-125 | x | x | x | confirm-later |\n| L-38 | x | x | x | deferred |\n",
                encoding="utf-8")
            (app / "product/notes.md").write_text(
                f"[[{marker}]](docs/L-125) L-38\n"
                f"[[{marker}]](docs/L-38) L-125\n"
                f"[[{marker}]][L-125]\n"
                f"[L-125](docs/L-38) [**[{marker}]**](docs/L-38)\n"
                f'[[{marker}]](docs/L-38 "see [{marker} L-38]") L-125\n', encoding="utf-8")
            ctx = check_config.Context(app, stack_root=stack)
            failures = check_config.check_confirm_markers(ctx).failures
            self.assertEqual([line.split(":")[1] for line in failures], ["1", "3"])
            self.assertIn("L-38, a deferred row", failures[0])
            self.assertIn("no ledger row", failures[1])

    def test_plan_paths_must_already_be_canonical(self):
        for path in ("config//a", "config/a/", "config/a ", " product/a", "product/a//b"):
            with self.subTest(path=path):
                canonical, problem = check_config.canonical_plan_path(path)
                self.assertIsNone(canonical)
                self.assertIsNotNone(problem)
        for path in ("config/a", "product/a/b"):
            self.assertEqual(check_config.canonical_plan_path(path), (path, None))

    def test_onboarding_path_with_nul_is_a_plan_error(self):
        with tempfile.TemporaryDirectory() as tmp:
            app, stack = Path(tmp) / "app", Path(tmp) / "stack"
            (app / "config").mkdir(parents=True)
            (app / "config/project.toml").touch()
            (stack / "templates").mkdir(parents=True)
            (stack / check_config.ONBOARDING_FILE).write_text(
                '[[steps]]\nstep = 1\ntitle = "Project"\nwhy = "Identity"\n'
                'files = ["config/pro\\u0000ject.toml"]\nneeds_targets = []\nafter = []\n',
                encoding="utf-8")
            ctx = check_config.Context(app, stack_root=stack)
            failures = check_config.check_fill_markers(ctx).failures
            self.assertEqual(len(failures), 1, failures)
            self.assertIn("NUL", failures[0])
            errors = io.StringIO()
            with redirect_stdout(io.StringIO()), redirect_stderr(errors):
                status = check_config.main(["--stack-root", str(stack), "--app-root", str(app), "--todo"])
            self.assertEqual(status, 2)
            self.assertIn(failures[0], errors.getvalue())
            self.assertNotIn("\x00", errors.getvalue())

    def test_todo_matches_whole_paths_including_scaffolds(self):
        ctx = library_context()
        scaffolds = ("product/compliance/.gitkeep", "product/overrides/.gitkeep")
        backup = "product/contracts/market.toml.bak"
        ctx.app_errors = {path: "unreadable" for path in (*scaffolds, backup)}
        output = io.StringIO()
        with mock.patch.object(check_config, "CHECKS", (check_config.check_fill_markers,)), redirect_stdout(output):
            self.assertEqual(check_config.todo_report(ctx), 1)
        lines = output.getvalue().splitlines()
        other = lines.index("other checks:")
        self.assertTrue(lines[other - 3].startswith("step 19  "), lines)
        self.assertEqual(lines[other - 2:other], [f"  fill-markers: {path}: unreadable" for path in scaffolds])
        self.assertEqual(lines[other + 1], f"  fill-markers: {backup}: unreadable")

    def test_todo_assigns_root_anchored_market_failure_to_its_step(self):
        ctx = library_context()
        del ctx.toml[ctx.path("product/contracts/market.toml")]["market"]["payment_rail"]
        output = io.StringIO()
        with mock.patch.object(check_config, "CHECKS", (check_config.check_data_refs,)), redirect_stdout(output):
            self.assertEqual(check_config.todo_report(ctx), 1)
        lines = output.getvalue().splitlines()
        error = next(line for line in lines if "market.payment_rail" in line)
        self.assertTrue(lines[lines.index(error) - 1].startswith("step 3  "), lines)
        self.assertNotIn("other checks:", lines)


class DeclarationEffectsTests(unittest.TestCase):
    scan_targets = lexer.DeclarationVisibilityTests.scan_targets

    def assert_findings(self, code, expected, lang="python"):
        allow = '[target.source.stdlib]\nreason = "Library names"\nnames = ["Path", "Infinity", "NaN"]'
        findings, _ = self.scan_targets(lang, "source", (), (code,), "", allow=allow)
        self.assertEqual([(f["kind"], f["name"], f["context"]) for f in findings], expected, code)

    def assert_factory(self, code, bound):
        self.assert_findings(code + "\nFactory()", [] if bound else [("K1", "Factory", "ctor")])

    def assert_consumption_order(self, statement, body="yield Fault.Path()"):
        for before, after in (("", "import pathlib as Fault"), ("import pathlib as Fault", "del Fault")):
            with self.subTest(statement=statement, before=before):
                code = f"{before}\ndef defer():\n    {body}\n{statement}\n{after}"
                self.assert_findings(code, [] if before else [("K1", "Fault", "receiver")])

    def test_next_stops_after_evaluating_first_yield(self):
        for action, complete in (("next(g)", False), ("list(g)", True),
                                 ("next(g); list(alias)", True), ("next(g); next(alias, None)", True)):
            for before, change in (("", "Factory = int"), ("Factory = int", "del Factory")):
                with self.subTest(action=action, change=change):
                    code = f"""{before}
def defer():
    global Factory
    yield 1
    {change}
g = alias = defer()
{action}"""
                    self.assert_factory(code, bool(before) != complete)
        self.assert_consumption_order("next(defer())")
        self.assert_factory("def defer():\n    global Factory\n    yield (Factory := int)\n    del Factory\n"
                            "next(defer())", True)

    def test_generator_resume_preserves_locals_and_does_not_replay_globals(self):
        code = """def defer():
    global Factory
    Factory = int
    import pathlib as Local
    yield 1
    yield Local.Path()
g = defer()
next(g)
del Factory
next(g)"""
        self.assert_factory(code, False)

    def test_min_max_only_iterate_single_argument(self):
        for name in ("min", "max"):
            for args, consumed in (("g", True), ("g, key=id", True), ("g, g, key=id", False),
                                   ("g, g, g, key=id", False), ("*(g, g), key=id", False)):
                with self.subTest(name=name, args=args):
                    call = f"{name}({args})"
                    self.assert_factory(f"g = ((Factory := int) for _ in [1])\n{call}", consumed)
                    if consumed:
                        self.assert_consumption_order(f"g = defer()\n{call}")
                    else:
                        self.assert_findings(
                            f"g = (Fault.Path() for _ in [1])\n{call}\nimport pathlib as Fault\nnext(g)", [])

    @unittest.skipUnless(sys.version_info >= (3, 12), "requires type statement syntax")
    def test_alias_first_access_observes_callers_pending_globals(self):
        install = "from pathlib import Path as FilePath"
        for before, change in (("", install), (install, "del FilePath")):
            for read in ("Record.__value__()", "read()"):
                with self.subTest(before=before, read=read):
                    code = f"""{before}
type Record = FilePath
def read(): return Record.__value__()
def use():
    global FilePath
    {change}
    return {read}
use()"""
                    self.assert_findings(code, [("K1", "FilePath", "type")] if before else [])
        self.assert_findings("type Record = FilePath\ndef use():\n    FilePath = int\n"
                             "    return Record.__value__()\nuse()", [("K1", "FilePath", "type")])

    def test_named_expressions_keep_iterable_identity(self):
        for action in ("next(g := defer())", "(g := defer()); next(g)", "alias = (g := defer()); list(alias)",
                       "next(g := defer()); list(g)"):
            self.assert_consumption_order(action)
        self.assert_factory("(items := [1])\n[(Factory := int) for _ in items]", True)
        self.assert_factory("items = [1]\n(alias := items)\nalias.clear()\n"
                            "[(Factory := int) for _ in items]", False)

    def test_eager_assignment_and_extend_consume_even_without_counts(self):
        for target in ("[]", "list()", "make_items()"):
            for action in ("items[:] = defer()", "items.extend(defer())"):
                self.assert_consumption_order(f"items = {target}\n{action}")
        for target in ("x,", "[x]", "x, *rest"):
            self.assert_consumption_order(f"{target} = defer()")
        self.assert_consumption_order("a, b = defer()", "yield 1; yield Fault.Path()")
        self.assert_consumption_order("class Box: pass\nbox = Box()\nbox.items = []\nbox.items.extend(defer())")

    def assert_iterations(self, initial, changes, runs):
        self.assert_factory(f"items = alias = {initial}\n{changes}\n[(Factory := int) for _ in items]", runs)

    def test_dictionary_growth_counts_distinct_literal_keys(self):
        for key, runs in (("2", True), ("1", False), ("True", False), ("1.0", False),
                          ("-1", True), ("'1'", True)):
            with self.subTest(key=key):
                self.assert_iterations("{1: 0}", f"alias[{key}] = 9; del items[1]", runs)
        self.assert_iterations("{}", "items[1] = 0; alias[1] = 1; del items[1]", False)
        self.assert_iterations("{1: 0}", "del alias[1]; items[1] = 2", True)
        self.assert_iterations("{1: 0}", "items.clear(); alias[1] = 2", True)
        self.assert_iterations("{1: 0}", "alias.pop(1); items[1] = 2", True)

    def test_list_growth_and_removal_through_aliases(self):
        for change in ("append(2)", "insert(0, 2)", "extend([2])", "extend(range(1))", "extend(items)"):
            with self.subTest(change=change):
                self.assert_iterations("[1]", f"alias.{change}; items.pop()", True)
                self.assert_iterations("[1]", f"alias.{change}; items.pop(); alias.pop()", False)
        self.assert_iterations("[]", "alias.extend([1, 2]); items.pop()", True)
        self.assert_iterations("[]", "alias.extend([])", False)
        self.assert_iterations("[1]", "alias[0] = 2; items.pop()", False)
        self.assert_iterations("list()", "items.append(1)", True)

    def test_repeated_calls_reuse_fresh_and_shared_collections(self):
        visitor = check_config._DeclPythonUses
        for source in ("[]", "[1]", "shared", "items"):
            with self.subTest(source=source):
                lines = [f"def leaf(): global items; items = {source}"]
                if source in ("shared", "items"):
                    lines.insert(0, "items = shared = [1]")
                name = "leaf"
                for index in range(12):
                    lines.append(f"def step{index}(): {name}(); {name}()")
                    name = f"step{index}"
                lines.append(f"{name}()")
                if source in ("shared", "items"):
                    lines.append("shared.clear()")
                lines.append("[(Factory := int) for _ in items]")
                with mock.patch.object(visitor, "visit_body", autospec=True,
                                       side_effect=visitor.visit_body) as visits:
                    self.assert_factory("\n".join(lines), source == "[1]")
                    self.assertLessEqual(visits.call_count, 20)

    def test_cached_rebinding_detaches_old_aliases(self):
        for scope in ("module", "function"):
            with self.subTest(scope=scope):
                body = "reset(); saved = items; reset(); saved.clear()"
                if scope == "function":
                    body = f"def run(): {body}\nrun()"
                self.assert_factory(f"def reset(): global items; items = [1]\n{body}\n"
                                    "[(Factory := int) for _ in items]", True)
        self.assert_factory("def reset(): global items; items = [1]\nreset(); items.clear(); reset()\n"
                            "[(Factory := int) for _ in items]", True)
        self.assert_factory("items = saved = [1]\ndef reset(): global items; items = [1]\n"
                            "reset(); reset(); saved.clear()\n[(Factory := int) for _ in items]", True)

    def test_discard_removes_at_most_one(self):
        for initial, runs in (("{1, 2}", True), ("{1}", False), ("{1, 1}", False)):
            for receiver in ("items", "alias"):
                with self.subTest(initial=initial, receiver=receiver):
                    self.assert_iterations(initial, f"{receiver}.discard(1)", runs)
        self.assert_iterations("{1, 2}", "alias.discard(1); items.discard(2)", False)

    def test_generator_iterations_require_reachable_yields(self):
        for body, runs in (("yield 1", True), ("yield; return", True), ("return; yield 1", False),
                           ("if False: yield 1", False), ("if True: return\n    yield 1", False),
                           ("if flag: return\n    yield 1", False), ("if False: return\n    yield 1", True)):
            for action in ("[(Factory := int) for _ in g]",
                           "items = []; items[:] = g; [(Factory := int) for _ in items]",
                           "items = []; items.extend(g); [(Factory := int) for _ in items]",
                           "for _ in g: Factory = int"):
                with self.subTest(body=body, action=action):
                    self.assert_factory(f"def once():\n    {body}\ng = once()\n{action}", runs)
        self.assert_factory("def once(): yield 1\ng = once(); next(g)\n[(Factory := int) for _ in g]", False)
        self.assert_factory("def twice(): yield 1; yield 2\ng = twice(); next(g)\n"
                            "[(Factory := int) for _ in g]", True)
        self.assert_factory("def once(): yield 1\n[(Factory := int) for _ in once()]", True)
        self.assert_factory("def once(): yield 1\nfor _ in once(): Factory = int", True)

    @unittest.skipUnless(sys.version_info >= (3, 12), "requires type statement syntax")
    def test_simple_aliases_share_first_value_access(self):
        install = "from pathlib import Path as FilePath"
        for before, after in (("", install), (install, "del FilePath")):
            for first, second in (("Other", "Record"), ("Record", "Other"), ("Third", "Other")):
                with self.subTest(before=before, first=first):
                    code = (f"{before}\ntype Record = FilePath\nOther = Record\nThird = Other\n"
                            f"{first}.__value__()\n{after}\n{second}.__value__()")
                    self.assert_findings(code, [] if before else [("K1", "FilePath", "type")])
        self.assert_findings(f"type Record = FilePath\nOther = Record\nOther = int\n{install}", [])

    def test_module_class_becomes_visible_only_after_its_suite(self):
        for use in ("Factory()", "class Other: instance = Factory()", "def use(): Factory()\nuse()"):
            for prior in ("", "Factory = int", "class Factory: pass"):
                with self.subTest(prior=prior, use=use):
                    code = f"{prior}\n{use}\nclass Factory: pass\nFactory()"
                    self.assert_findings(code, [] if prior else [("K1", "Factory", "ctor")])
        self.assert_findings("def use(): Factory()\nclass Factory: pass\nuse()", [])

    def test_fresh_collection_mutations_reuse_post_write_state(self):
        visitor = check_config._DeclPythonUses
        for body in ("items = list(); items.append(1)", "items = {}; items[1] = 1"):
            with self.subTest(body=body):
                lines = [f"def leaf(): global items; {body}"]
                name = "leaf"
                for index in range(12):
                    lines.append(f"def step{index}(): {name}(); {name}()")
                    name = f"step{index}"
                lines.extend((f"{name}()", "[(Factory := int) for _ in items]"))
                with mock.patch.object(visitor, "visit_body", autospec=True,
                                       side_effect=visitor.visit_body) as visits:
                    self.assert_factory("\n".join(lines), True)
                    self.assertLessEqual(visits.call_count, 20)
                self.assert_factory(f"{lines[0]}\nleaf(); saved = items; leaf(); saved.clear()\n"
                                    "[(Factory := int) for _ in items]", True)

    def test_fresh_collections_reuse_state_across_helpers_and_comprehensions(self):
        visitor = check_config._DeclPythonUses
        for helper, body in (("def fill(): items.append(1)", "items = list(); fill()"),
                             ("def fill(): items[1] = 1", "items = {}; fill()"),
                             ("", "items = [1]; [x for _ in [1] for x in items]")):
            with self.subTest(body=body):
                lines = [helper, f"def leaf(): global items; {body}"]
                name = "leaf"
                for index in range(12):
                    lines.append(f"def step{index}(): {name}(); {name}()")
                    name = f"step{index}"
                lines.extend((f"{name}()", "[(Factory := int) for _ in items]"))
                with mock.patch.object(visitor, "visit_body", autospec=True,
                                       side_effect=visitor.visit_body) as visits:
                    self.assert_factory("\n".join(lines), True)
                    self.assertLessEqual(visits.call_count, 30)

    def test_shadowed_collection_reads_reuse_post_write_state(self):
        visitor = check_config._DeclPythonUses
        for helper, body, populated in (
                ("def fill(): items = []; items.append(1)", "items = []; fill()", False),
                ("def fill(items): items.append(1)", "items = []; fill([])", False),
                ("", "items = [1]; [x for items in [[1]] for x in items]", True)):
            with self.subTest(helper=helper, body=body):
                lines = [helper, f"def leaf(): global items; {body}"]
                name = "leaf"
                for index in range(12):
                    lines.append(f"def step{index}(): {name}(); {name}()")
                    name = f"step{index}"
                lines.extend((f"{name}()", "[(Factory := int) for _ in items]"))
                with mock.patch.object(visitor, "visit_body", autospec=True,
                                       side_effect=visitor.visit_body) as visits:
                    self.assert_factory("\n".join(lines), populated)
                    self.assertLessEqual(visits.call_count, 20)

    def test_nested_reads_before_rebinding_still_observe_previous_collection(self):
        for read in ("observe()", "[(Factory := int) for _ in [1] for x in items]"):
            with self.subTest(read=read):
                self.assert_factory(f"""items = []
def observe():
    global Factory
    [(Factory := int) for x in items]
def replace():
    global items, Factory
    {read}
    items = [1]
    [x for _ in [1] for x in items]
replace()
replace()""", True)

    def test_read_before_rebinding_still_observes_previous_collection(self):
        self.assert_factory("""items = []
def replace():
    global items, Factory
    [(Factory := int) for _ in items]
    items = list()
    items.append(1)
replace()
replace()""", True)

    def test_partial_consumption_checks_only_the_unvisited_tail(self):
        self.assert_findings("""def defer():
    global Factory
    yield 1
    Missing()
    Factory = int
next(defer())
Factory()""", [("K1", "Missing", "ctor"), ("K1", "Factory", "ctor")])
        self.assert_findings("""import pathlib as First
def defer():
    import pathlib as Local
    yield First.Path()
    Local.Path()
    Later.Path()
g = defer()
next(g)
del First
import pathlib as Later""", [])
        self.assert_findings("""def defer():
    yield 1
    yield Later.Path()
g = defer()
next(g)
import pathlib as Later
next(g)
del Later""", [])

    def test_assigned_and_delegated_yields_enter_loop_bodies(self):
        for statement in ("received = yield 1", "yield from [1]", "received = yield from [1]"):
            with self.subTest(statement=statement):
                self.assert_findings(f"def defer(): {statement}\nfor value in defer(): Missing()",
                                     [("K1", "Missing", "ctor")])
        self.assert_factory("def defer(): yield from []\nfor value in defer(): Factory = int", False)

    def test_assigned_and_delegated_yields_suspend_before_writes(self):
        for statement in ("received = yield 1", "yield from [1]", "received = yield from [1]"):
            with self.subTest(statement=statement):
                code = f"def defer(): global Factory; {statement}; Factory = int\ng = defer()\nnext(g)"
                self.assert_factory(code, False)
                self.assert_factory(code + "\nlist(g)", True)
        code = "def defer(): global Factory; Factory = yield 1\ng = defer()\nnext(g)"
        self.assert_factory(code, False)
        self.assert_factory(code + "\nnext(g, None)", True)
        code = "def defer(): global Factory; yield from [1, 2]; Factory = int\ng = defer()\nnext(g); next(g)"
        self.assert_factory(code, False)
        self.assert_factory(code + "\nlist(g)", True)

    def test_extend_on_list_expressions_consumes_at_the_call(self):
        for receiver in ("items[:]", "items.copy()", "list[int]()"):
            self.assert_consumption_order(f"items = []\n{receiver}.extend(defer())")
        for receiver in ("items[:]", "items.copy()"):
            self.assert_consumption_order(f"items = make_items()\n{receiver}.extend(defer())")
            self.assert_iterations("[]", f"{receiver}.extend([1])", False)

    def test_extend_on_list_operations_consumes_at_the_call(self):
        for receiver in ("([] + [])", "([] * 2)", "sorted([])", "(2 * [])", "(items + [])",
                         "((sorted([]) + items) * 2)"):
            self.assert_consumption_order(f"items = []\n{receiver}.extend(defer())")

    def test_parameterized_and_imported_consumers_run_generators_at_the_call(self):
        for call in ("list[int]", "tuple[int, ...]", "set[int]", "frozenset[int]",
                     "from builtins import list\nlist", "from builtins import sorted\nsorted",
                     "from builtins import list as make_list\nmake_list",
                     "from builtins import tuple as collect\ncollect[int, ...]"):
            with self.subTest(call=call):
                self.assert_consumption_order(f"{call}(defer())")
                self.assert_factory(f"def defer(): global Factory; Factory = int; yield 1\n{call}(defer())", True)

    def test_non_builtin_and_rebound_consumers_leave_generators_deferred(self):
        for call in ("from custom import list\nlist", "from .builtins import sorted\nsorted",
                     "from builtins import list as make_list\nmake_list = sink\nmake_list",
                     "list = sink\nlist[int]"):
            with self.subTest(call=call):
                self.assert_factory(f"g = ((Factory := int) for _ in [1])\n{call}(g)", False)

    def test_extend_after_deleting_a_builtin_shadow(self):
        for name, receiver in (("sorted", "sorted([])"), ("list", "list()"), ("list", "list[int]()")):
            with self.subTest(receiver=receiver):
                prefix = f"{name} = 42\ndel {name}\n"
                self.assert_consumption_order(f"{prefix}{receiver}.extend(defer())")
                self.assert_factory(f"{prefix}{name} = sink\ng = ((Factory := int) for _ in [1])\n"
                                    f"{receiver}.extend(g)", False)
        self.assert_consumption_order("from builtins import list as make_list\nmake_list[int]().extend(defer())")

    def test_shadowed_sorted_does_not_imply_a_list_receiver(self):
        self.assert_factory("""class Sink:
    def extend(self, values): pass
def sorted(items): return Sink()
g = ((Factory := int) for _ in [1])
sorted([]).extend(g)""", False)

    def test_extend_on_non_list_expressions_leaves_generators_deferred(self):
        for receiver in ("sink[:]", "sink.copy()", "list[int]()"):
            with self.subTest(receiver=receiver):
                self.assert_factory(f"""class Sink:
    def extend(self, values): pass
    def copy(self): return self
    def __getitem__(self, key): return self
    def __class_getitem__(cls, key): return cls
sink = Sink()
list = Sink
g = ((Factory := int) for _ in [1])
{receiver}.extend(g)""", False)

    def test_declared_extend_method_does_not_consume_the_argument(self):
        definition = """class Sink:
    @staticmethod
    def extend(values): pass
sink = Sink()
"""
        for receiver in ("Sink", "sink", "Sink()"):
            with self.subTest(receiver=receiver):
                action = f"{receiver}.extend(g)"
                self.assert_factory(definition + f"g = ((Factory := int) for _ in [1])\n{action}", False)
                self.assert_findings(definition + f"g = (Fault.Path() for _ in [1])\n{action}\n"
                                     "import pathlib as Fault\nnext(g)", [])
        self.assert_factory(definition + "Sink = []\ng = ((Factory := int) for _ in [1])\nSink.extend(g)", True)

    def test_extend_only_consumes_through_list_bindings(self):
        for value, consumes in (("[]", True), ("list()", True), ("[x for x in []]", True),
                                ("{}", False), ("set()", False), ("(1,)", False), ("0", False)):
            with self.subTest(value=value):
                self.assert_factory(f"items = {value}\nalias = items\n"
                                    "g = ((Factory := int) for _ in [1])\nalias.extend(g)", consumes)

    def test_implicit_generic_alias_calls_respect_declaration_order(self):
        for alias, call, context in (("list[int]", "Record()", "ctor"),
                                     ("dict[str, int]", "Record.fromkeys([])", "receiver")):
            for prefix in ("", "class Holder: value = "):
                with self.subTest(alias=alias, prefix=prefix):
                    declaration = f"Record = {alias}"
                    self.assert_findings(f"{prefix}{call}\n{declaration}", [("K1", "Record", context)])
                    self.assert_findings(f"{declaration}\n{prefix}{call}", [])

    def test_union_aliases_require_type_operands(self):
        consumer = "from schema import Record\ndef read(value: Record): pass"
        for value, exported in (("list[int] | None", True), ("dict[str, int] | list[int]", True),
                                ("None | list[int] | str", True), ("int | str", True),
                                ("None | None", False), ("list[int] | 1", False), ("Code | None", False),
                                ("list[int] + list[int]", False), ("{} | {}", False)):
            with self.subTest(value=value):
                provider = f"Code = 1\nRecord = {value}"
                findings, _ = self.scan_targets("python", "source", (), (provider, consumer), "")
                self.assertEqual([(f["kind"], f["name"], f["context"]) for f in findings],
                                 [] if exported else [("K1", "Record", "import")])

    def test_value_lookups_do_not_export_type_aliases(self):
        for provider, exported in (('Table = {"User ID": 1}; Record = Table["User ID"]', False),
                                   ('Table = {"Code": 1}; Record = Table["Code"]', False),
                                   ('Record = Table["Code"]', False), ('Record = list["User ID"]', False),
                                   ("Table = {int: 1}; Record = Table[int]", False),
                                   ("Optional = {int: 1}; Record = Optional[int]", False),
                                   ("Table = {}; Record = Table[int]; Table = list", False),
                                   ("Table = {}; Table = list; Record = Table[int]", True),
                                   ('Record = list["Code"]', True), ('Record = Optional["list[int]"]', True),
                                   ('import typing; Record = typing.Annotated["Code", "User ID"]', True),
                                   ('Record = tuple["code", "None"]', True),
                                   ('Record = Literal["User ID"]', True),
                                   ("class Box(list): pass\nRecord = Box[int]", True)):
            for consumer, context in (("def read(value: Record): pass", "type"), ("Record()", "ctor")):
                with self.subTest(provider=provider, consumer=consumer):
                    findings, _ = self.scan_targets("python", "source", (), (provider, consumer), "")
                    self.assertEqual([(f["kind"], f["name"], f["context"]) for f in findings],
                                     [] if exported else [("K1", "Record", context)])

    def test_eager_builtin_generic_arguments_require_an_earlier_declaration(self):
        for name in ("type", "frozenset"):
            with self.subTest(name=name):
                use = f"Alias = {name}[Record]"
                self.assert_findings(use, [("K1", "Record", "type")])
                self.assert_findings(f"{use}\nRecord = list[int]", [("K1", "Record", "type")])
                self.assert_findings(f"Record = list[int]\n{use}", [])

    def test_eager_type_references_respect_alias_order(self):
        for use, context in (("class Child(Record): pass", "base"), ("Alias = list[Record]", "type"),
                             ("isinstance(0, Record)", "isinstance")):
            for declaration in ("Record = list[int]", "Record: typing.TypeAlias = int"):
                with self.subTest(use=use, declaration=declaration):
                    self.assert_findings(f"import typing\n{use}\n{declaration}", [("K1", "Record", context)])
                    self.assert_findings(f"import typing\n{declaration}\n{use}", [])

    def test_deferred_type_references_can_use_later_aliases(self):
        for use in ("from __future__ import annotations\ndef read(x: Record): pass", "x: 'Record'"):
            self.assert_findings(f"{use}\nRecord = list[int]", [])
        if sys.version_info >= (3, 12):
            self.assert_findings("type Alias = list[Record]\nRecord = list[int]\nAlias.__value__", [])

    def test_column_zero_keyword_does_not_hide_a_visible_declaration(self):
        consumer = "Record()\ndef send(**kwargs): pass\nsend(\nRecord=list[int],\n)"
        findings, _ = self.scan_targets("python", "source", (), ("class Record: pass", consumer), "")
        self.assertEqual(findings, [])

    def test_column_zero_keyword_does_not_export_an_alias(self):
        provider = "def send(**kwargs): pass\nsend(\nRecord=list[int],\n)"
        findings, _ = self.scan_targets("python", "source", (), (provider, "Record()"), "")
        self.assertEqual([(f["kind"], f["name"], f["context"]) for f in findings], [("K1", "Record", "ctor")])

    def test_module_type_alias_calls_respect_declaration_order(self):
        cases = [("Record: TypeAlias = int", "Record()", "ctor"), ("Record: Marker = int", "Record()", "ctor")]
        if sys.version_info >= (3, 12):
            cases.append(("type Record = int", "Record.__value__()", "receiver"))
        for declaration, call, context in cases:
            for prefix in ("", "class Other: "):
                with self.subTest(declaration=declaration, prefix=prefix):
                    header = "from typing import TypeAlias, TypeAlias as Marker"
                    allow = '[target.source.stdlib]\nreason = "Typing marker"\nnames = ["TypeAlias"]'
                    for code, expected in ((f"{prefix}{call}\n{declaration}", [("K1", "Record", context)]),
                                           (f"{declaration}\n{prefix}{call}", [])):
                        findings, _ = self.scan_targets("python", "source", (), (f"{header}\n{code}",), "", allow)
                        self.assertEqual([(f["kind"], f["name"], f["context"]) for f in findings], expected)

    def test_shadowable_numeric_globals_resolve_callable_fields(self):
        for name in ("NaN", "Infinity"):
            for binding in ("", f"const {name} = () => {{}};", f"const {name} = 42;"):
                for field in (name, "alias"):
                    with self.subTest(binding=binding, field=field):
                        code = (f"export {{}};\n{binding}\nconst alias = {name};\n"
                                "interface Spec { read(): void; }\n"
                                f"class Example implements Spec {{ read = {field}; }}")
                        expected = [] if "=>" in binding else [("K2", "read", "Example conforms to Spec")]
                        self.assert_findings(code, expected, "typescript")

    def test_exported_numeric_names_preserve_their_binding(self):
        consumer = ('import run from "./example-0";\ninterface Spec { read(): void; }\n'
                    'class Example implements Spec { read = run; }')
        for name in ("NaN", "Infinity"):
            for binding in ("", f"const {name} = () => {{}};", f"const {name} = 42;"):
                for field in (name, "alias"):
                    with self.subTest(name=name, binding=binding, field=field):
                        provider = f"{binding} const alias = {name}; export default {field};"
                        findings, _ = self.scan_targets("typescript", "source", (), (provider, consumer), "",
                                                        allow='[target.source.stdlib]\nreason = "Global values"\n'
                                                              'names = ["Infinity", "NaN"]')
                        self.assertEqual([(f["kind"], f["name"]) for f in findings],
                                         [] if "=>" in binding else [("K2", "read")])


class ContractInventoryTests(unittest.TestCase):
    def setUp(self):
        self.ctx = library_context()

    def contract(self, name):
        return self.ctx.toml[self.ctx.path(f"product/contracts/{name}.toml")]

    def assert_problem(self, *fragments):
        failures = check_config.check_data_refs(self.ctx).failures
        self.assertEqual(len(failures), 1, failures)
        for fragment in fragments:
            self.assertIn(fragment, failures[0])

    def test_registry_server_status_requires_a_wire_mapping(self):
        row = self.contract("error-codes")["registry"][0]
        for status in (418, 422, 599):
            with self.subTest(status=status):
                row["http_status"] = status
                self.assert_problem("http_status")
        row["http_status"] = 426
        self.assertEqual(check_config.check_data_refs(self.ctx).failures, [])

    def test_registry_c_status_cannot_be_success(self):
        self.contract("error-codes")["registry"][0]["c_status"] = "OK"
        self.assert_problem("c_status")

    def test_registry_since_is_unsigned_32_bit_integer(self):
        row = self.contract("error-codes")["registry"][0]
        for since in (-1, True, 1.0, 2**32):
            with self.subTest(since=since):
                row["since"] = since
                self.assert_problem("since")
        for since in (1, 2**32 - 1):
            row["since"] = since
            self.assertEqual(check_config.check_data_refs(self.ctx).failures, [])

    def test_server_errors_start_at_protocol_one(self):
        self.contract("error-codes")["registry"][0]["since"] = 0
        self.assert_problem("since")

    def test_no_client_routes_can_leave_only_comments(self):
        self.contract("contract-inventory")["api_presentation"]["constants"]["path_constant_names"] = []
        self.contract("wire-routes").clear()
        self.assertEqual(check_config.check_data_refs(self.ctx).failures, [])

    def test_route_alias_cannot_redeclare_stack_endpoint(self):
        self.contract("wire-routes")["paths"]["PATH_DIAGNOSTIC"] = {"method": "POST, GET", "path": "/api/v1/health"}
        self.assert_problem("PATH_HEALTH", "GET", "PATH_DIAGNOSTIC")

    def test_route_table_needs_an_endpoint(self):
        self.contract("wire-routes")["paths"]["PATH_LOANS"] = {}
        self.assert_problem("PATH_LOANS", "method", "path")

    def test_deferred_or_disabled_modules_still_require_known_paths_and_features(self):
        modules = self.contract("kotlin-app-modules")["feature_modules"]
        for flags in ({"phase": 2}, {"generated": False}, {"included_in_settings": False}):
            modules[1:] = [dict(modules[0], gradle_path=":feature:archive", feature_ids=["LF-99"], **flags)]
            failures = check_config.check_data_refs(self.ctx).failures
            for detail in ("undeclared", "LF-99"):
                self.assertTrue(any(detail in f for f in failures), failures)

    def test_routes_outside_presentation_inventory_require_tables(self):
        self.contract("wire-routes")["paths"]["PATH_APPROVALS"] = "/api/v1/approvals"
        self.assert_problem("wire-routes.toml", "PATH_APPROVALS")

    def test_route_shapes_and_method_tokens(self):
        route = self.contract("wire-routes")["paths"]["PATH_LOANS"]
        route.update(method="GET", path="/api/v1/plans/{id}")
        self.assert_problem("duplicates", "plans")
        for method, path in (("GET POST", "/api/v1/loans"), ("GET", "/health")):
            route.update(method=method, path=path)
            self.assert_problem("PATH_LOANS", "method and path")

    def test_client_routes_cannot_redefine_stack_paths(self):
        paths = self.contract("wire-routes")["paths"]
        names = self.contract("contract-inventory")["api_presentation"]["constants"]["path_constant_names"]
        names[names.index("PATH_LOANS")] = "PATH_HEALTH"
        paths["PATH_HEALTH"] = paths.pop("PATH_LOANS")
        self.assert_problem("PATH_HEALTH", "wire-contract.toml")

    def test_extra_generated_paths_require_manifest_rows(self):
        modules = self.contract("kotlin-app-modules")["feature_modules"]
        for path in (":feature:archive", ":app"):
            with self.subTest(path=path):
                modules[1:] = [dict(modules[0], gradle_path=path)]
                self.assert_problem(path, "undeclared")

    def test_generated_feature_ids_match_scope_and_module(self):
        module = self.contract("kotlin-app-modules")["feature_modules"][0]
        module["feature_ids"] = ["LF-99"]
        self.assert_problem("unknown", "LF-99")
        module["feature_ids"] = ["LF-01"]
        self.assert_problem("feature_ids", "product.toml")

    def test_kotlin_phase_must_be_an_integer(self):
        module = self.contract("kotlin-app-modules")["feature_modules"][0]
        for phase in (True, 1.0):
            with self.subTest(phase=phase):
                module["phase"] = phase
                failures = check_config.check_data_refs(self.ctx).failures
                self.assertTrue(any("invalid phase" in f for f in failures), failures)

    def test_nul_data_reference_is_a_todo_failure(self):
        rule = self.ctx.path(check_config.WIRE_CONTRACT_FILE)
        self.ctx.toml[rule] = {"data": {"paths": "product/a\x00.toml"}}
        output = io.StringIO()
        with mock.patch.object(check_config, "CHECKS", (check_config.check_data_refs,)), redirect_stdout(output):
            self.assertEqual(check_config.todo_report(self.ctx), 1)
        self.assertIn("[data] paths path contains NUL", output.getvalue())
        self.assertNotIn("\x00", output.getvalue())

    def test_generation_requires_keys_in_referenced_product_data(self):
        guide = self.ctx.path("_blueprints/GENERATION.md").read_text(encoding="utf-8")
        row = next(line for line in guide.splitlines() if line.startswith("| 14 |") and "data-refs" in line)
        self.assertIn("root of the referenced product data file", row)
        self.assertNotIn("or the rule", row)

    def test_required_keys_cannot_come_from_rule_tables_or_prose(self):
        del self.contract("privacy")["play_policy"]
        del self.contract("observability")["log_field_allowlist"]["fields"]
        failures = check_config.check_data_refs(self.ctx).failures
        self.assertEqual(len(failures), 2, failures)
        for file, key in (("privacy", "play_policy"), ("observability", "log_field_allowlist.fields")):
            self.assertTrue(any(f"{file}.toml" in line and key in line for line in failures), failures)

    def test_required_key_is_relative_to_the_product_file_root(self):
        data = self.contract("market")
        rail = data["market"].pop("payment_rail")
        data["market"]["market"] = {"payment_rail": rail}
        self.assert_problem("market.toml", "market.payment_rail")
        del data["market"]["market"]
        data["items"] = [{"name": "market.payment_rail"}]
        self.assert_problem("market.toml", "market.payment_rail")

    def test_required_phase_pii_and_handoff_keys_are_documented_and_checked(self):
        required = (
            ("features/feature-scope.toml", "phases.phase_2_task_kinds"),
            ("contracts/vocabularies.toml", "vocabulary.enums.PiiClass"),
            ("contracts/vocabularies.toml", "vocabulary.pii_class_groups.is_secret"),
            ("contracts/vocabularies.toml", "vocabulary.pii_class_groups.is_task_identifier"),
            ("contracts/contract-inventory.toml", "api_presentation.handoff.rail_scheme"),
        )
        lines = self.ctx.path("STACK.md").read_text(encoding="utf-8").splitlines()
        for file, key in required:
            row = next(line for line in lines if line.startswith(f"| `{file}` |"))
            self.assertIn(f"`{key}`", row)
            table, field = key.rsplit(".", 1)
            data = self.ctx.toml[self.ctx.path("product/" + file)]
            del check_config.dig(data, table)[field]
        failures = check_config.check_data_refs(self.ctx).failures
        self.assertEqual(len(failures), len(required), failures)
        for file, key in required:
            self.assertTrue(any(file in line and key in line for line in failures), failures)

    def test_registry_overlap_is_independent_of_required_codes(self):
        rule = self.ctx.toml[self.ctx.path(check_config.STACK_ERROR_CODES_FILE)]
        self.assertNotIn("required_registry", rule["data"])
        self.contract("error-codes")["registry"].append(rule["registry"][0].copy())
        self.assert_problem("error-codes.toml", rule["registry"][0]["code"], "repeats")

    def test_product_registry_codes_are_unique_even_when_status_differs(self):
        rows = self.contract("error-codes")["registry"]
        rows.append(dict(rows[0], http_status=409))
        self.assert_problem("error-codes.toml", rows[0]["code"], "duplicate")

    def test_registry_code_spelling_and_reserved_names(self):
        row = self.contract("error-codes")["registry"][0]
        for code in ("bad code!", "MiXeD", "BAD__NAME", "BAD_", "MODEL_PRIVATE",
                     check_config.unknown_code_fixture(self.ctx)):
            with self.subTest(code=code):
                row["code"] = code
                self.assert_problem("error-codes.toml", "row 1", "code")

    def test_registry_accepts_only_c_abi_status_names_or_none(self):
        row = self.contract("error-codes")["registry"][0]
        for status in ("NULL_POINTER", "None"):
            row["c_status"] = status
            self.assertEqual(check_config.check_data_refs(self.ctx).failures, [])
        for status in ("UNKNOWN_STATUS", ["NOT_FOUND"]):
            row["c_status"] = status
            self.assert_problem("error-codes.toml", "row 1", "c_status")

    def test_registry_requires_every_field_on_each_product_row(self):
        rows = self.contract("error-codes")["registry"]
        original = rows[-1]
        for field in ("code", "http_status", "c_status", "origin", "retired", "since", "meaning"):
            with self.subTest(field=field):
                rows[-1] = original.copy()
                del rows[-1][field]
                self.assert_problem("error-codes.toml", f"row {len(rows)}", field)

    def test_registry_distinguishes_an_empty_file_from_malformed_rows(self):
        registry = self.contract("error-codes")
        row = registry.pop("registry")[0]
        self.assertEqual(check_config.check_data_refs(self.ctx).failures, [])
        registry["registry"] = ["invalid"]
        self.assert_problem("error-codes.toml", "row 1", "table")
        registry["registry"] = [dict(row, http_status=True, retired=0, since=False, meaning=" ")]
        self.assert_problem("error-codes.toml", "row 1", "http_status", "retired", "since", "meaning")

    def test_registry_status_depends_on_the_code_origin(self):
        rows = self.contract("error-codes")["registry"]
        original = rows[0]
        for origin, status in (("server", "None"), ("server", 200), ("server", 416),
                               ("both", 302), ("both", 999), ("device", 409), ("plan", 403)):
            with self.subTest(origin=origin, status=status):
                rows[0] = dict(original, origin=origin, http_status=status)
                self.assert_problem("error-codes.toml", "row 1", "http_status")

    def test_inventory_requires_a_table_for_each_client_route(self):
        paths = self.contract("wire-routes")["paths"]
        self.assertEqual(check_config.check_data_refs(self.ctx).failures, [])
        del paths["PATH_LOANS"]
        self.assert_problem("wire-routes.toml", "PATH_LOANS")
        paths["PATH_LOANS"] = "/api/v1/loans"
        self.assert_problem("wire-routes.toml", "PATH_LOANS")

    def test_path_constant_names_in_inventory_and_route_tables(self):
        routes = self.contract("contract-inventory")["api_presentation"]["constants"]["path_constant_names"]
        paths = self.contract("wire-routes")["paths"]
        routes[0] = "LOANS"
        paths["LOANS"] = paths.pop("PATH_LOANS")
        failures = check_config.check_data_refs(self.ctx).failures
        for file in ("contract-inventory", "wire-routes"):
            self.assertTrue(any(f"{file}.toml" in line and "PATH_*" in line and "LOANS" in line
                                for line in failures), failures)
        routes.clear()
        paths["PATH_lower"] = paths.pop("LOANS")
        self.assert_problem("wire-routes.toml", "PATH_lower", "PATH_*")

    def test_active_kotlin_feature_modules_must_be_unique(self):
        modules = self.contract("kotlin-app-modules")["feature_modules"]
        modules.append(dict(modules[0], surfaces=["MemberSurface"]))
        self.assert_problem("kotlin-app-modules.toml", ":feature:shelving", "duplicate")
        modules[1]["generated"] = False
        self.assertTrue(any("duplicate" in f for f in check_config.check_data_refs(self.ctx).failures))

    def test_active_kotlin_features_need_matching_gradle_paths(self):
        contract = self.contract("kotlin-app-modules")
        module = contract["feature_modules"][0]
        for changes in (None, {"gradle_path": ":feature:unrelated"}, {"phase": 2},
                        {"generated": False}, {"included_in_settings": False}):
            with self.subTest(changes=changes):
                contract["feature_modules"] = [] if changes is None else [dict(module, **changes)]
                self.assert_problem("kotlin-app-modules.toml", ":feature:shelving")

    def test_kotlin_feature_coverage_without_sdk_skips_only_surfaces_and_deferred_modules(self):
        manifest = self.ctx.toml[self.ctx.path(check_config.MANIFEST_FILE)]
        manifest["targets"]["active"].remove("kotlin-sdk")
        manifest["modules"].append({"name": "later", "target": "kotlin-app", "phase": 2})
        modules = self.contract("kotlin-app-modules")["feature_modules"]
        del modules[0]["surfaces"]
        self.assertEqual(check_config.check_data_refs(self.ctx).failures, [])
        modules.clear()
        self.assert_problem("kotlin-app-modules.toml", ":feature:shelving")

    def test_cached_pin_literal_names_skips_external_stack_and_checks_consumer(self):
        with tempfile.TemporaryDirectory() as tmp:
            app, stack = Path(tmp) / "app", Path(tmp) / "stack"
            (app / "config").mkdir(parents=True)
            (app / "product" / "contracts").mkdir(parents=True)
            (app / "product" / "features").mkdir(parents=True)
            (app / "hachi.toml").write_text('version = "v1.0.2"\n', encoding="utf-8")
            (app / "config" / "project.toml").write_text(
                '[project]\nname = "echo"\ndisplay_name = "Echo"\nenv_prefix = "ECHO"\n'
                'c_prefix = "echo"\n[naming]\nforbidden_names = ["otherapp"]\n',
                encoding="utf-8",
            )
            (app / "product" / "features" / "feature-scope.toml").write_text(
                '[[features]]\nid = "ECHO-01"\nnotes = "Bridges claude and codex sessions."\n',
                encoding="utf-8",
            )
            (app / check_config.PROVIDERS_FILE).write_text(
                '[grep_patterns]\nprovider_words = ["claude", "codex"]\n',
                encoding="utf-8",
            )
            stack.mkdir()
            (stack / "README.md").write_text(
                "Run `echo ok` with claude or codex.\n", encoding="utf-8"
            )
            ctx = check_config.Context(app, stack_root=stack)
            self.assertTrue(ctx.cached_pin)
            res = check_config.check_literal_names(ctx)
            self.assertEqual(res.failures, [], res.failures)
            (app / "notes.md").write_text(
                "Leaked otherapp reference.\n", encoding="utf-8"
            )
            ctx_dirty = check_config.Context(app, stack_root=stack)
            failures = check_config.check_literal_names(ctx_dirty).failures
            self.assertEqual(len(failures), 1, failures)
            self.assertIn("otherapp", failures[0])

    def test_cached_pin_product_words_validates_vocabulary_and_skips_external_stack(self):
        with tempfile.TemporaryDirectory() as tmp:
            app, stack = Path(tmp) / "app", Path(tmp) / "stack"
            (app / "product").mkdir(parents=True)
            (app / "hachi.toml").write_text('version = "v1.0.2"\n', encoding="utf-8")
            (app / check_config.VOCABULARY_FILE).write_text(
                '[words]\nlist = ["SessionState"]\n[patterns]\nlist = []\n',
                encoding="utf-8",
            )
            (stack / "react-web").mkdir(parents=True)
            (stack / "scripts").mkdir(parents=True)
            (stack / check_config.CLEAN_TARGETS_FILE).write_text("react-web\n", encoding="utf-8")
            (stack / "react-web" / "template.toml").write_text(
                'code = "type SessionState = string;"\n', encoding="utf-8"
            )
            ctx = check_config.Context(app, stack_root=stack)
            self.assertTrue(ctx.cached_pin)
            self.assertEqual(check_config.check_product_words(ctx).failures, [])
            (app / check_config.VOCABULARY_FILE).write_text("[broken", encoding="utf-8")
            ctx_bad = check_config.Context(app, stack_root=stack)
            self.assertTrue(check_config.check_product_words(ctx_bad).failures)
