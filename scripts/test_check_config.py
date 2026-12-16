"""Regression tests for declaration evaluation order and collection effects."""

import sys
import unittest
from unittest import mock

if __package__:
    from .tests import test_declaration_lexer as lexer
else:
    from tests import test_declaration_lexer as lexer

check_config = lexer.check_config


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
